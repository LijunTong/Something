// 版本与更新检查。
// 版本号唯一来源：package.json 的 version。electron-builder 用它命名安装包，
// app.getVersion() 运行时读的也是它；GitHub tag 用 v + version（v1.0.0）保持一致。
const { app } = require('electron')
const fs = require('node:fs')
const path = require('node:path')
const { spawn } = require('node:child_process')
const { Readable, Transform } = require('node:stream')
const { pipeline } = require('node:stream/promises')
const logger = require('../log/logger.cjs')

// 发布仓库：检查更新只读这里的 latest release，不引入额外配置。
const OWNER_REPO = 'LijunTong/Something'
const REPO_URL = 'https://github.com/' + OWNER_REPO
const RELEASES_URL = REPO_URL + '/releases'
const OFFICIAL_LATEST_API = 'https://api.github.com/repos/' + OWNER_REPO + '/releases/latest'
const OFFICIAL_HOSTS = ['github.com', 'objects.githubusercontent.com', 'release-assets.githubusercontent.com']
const TIMEOUT_MS = 8000

// 端点解析：开发期验证可用环境变量指向本地假 release 服务；打包后（app.isPackaged）
// 一律用官方地址，覆盖全部失效。只有显式给了宿主白名单，才允许 http + 回环地址。
function resolveEndpoints(env, packaged) {
  if (packaged) {
    return { latestApi: OFFICIAL_LATEST_API, hosts: OFFICIAL_HOSTS.slice(), allowHttp: false, dev: false }
  }
  const latestApi = String((env && env.SOMETHING_UPDATE_LATEST_API) || '').trim() || OFFICIAL_LATEST_API
  const hosts = String((env && env.SOMETHING_UPDATE_ALLOWED_HOSTS) || '')
    .split(',').map(function (s) { return s.trim() }).filter(Boolean)
  return {
    latestApi: latestApi,
    hosts: hosts.length ? hosts : OFFICIAL_HOSTS.slice(),
    allowHttp: hosts.length > 0,
    dev: true
  }
}

// 首次使用时解析一次：check 与 download 共用同一份端点，避免中途环境变化导致不一致
let cachedEndpoints = null
function endpoints() {
  if (!cachedEndpoints) cachedEndpoints = resolveEndpoints(process.env, app.isPackaged)
  return cachedEndpoints
}

// 版本号归一：'v1.0.0' / '1.0.0-beta.1' -> { nums, pre }；无法解析返回 null
function parseVersion(v) {
  const m = String(v == null ? '' : v).trim().replace(/^v/i, '')
    .match(/^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?$/)
  if (!m) return null
  return { nums: [Number(m[1]), Number(m[2]), Number(m[3])], pre: m[4] || '' }
}

// latest 是否比 current 新：先比主次修订号，再按预发布标记（无标记的正式版更新）
function isNewer(latest, current) {
  const a = parseVersion(latest)
  if (!a) return false
  const b = parseVersion(current)
  if (!b) return true
  for (let i = 0; i < 3; i += 1) {
    if (a.nums[i] !== b.nums[i]) return a.nums[i] > b.nums[i]
  }
  if (a.pre === b.pre) return false
  if (!a.pre) return true
  if (!b.pre) return false
  return a.pre > b.pre
}

// 换代守卫：主版本 >= 2 表示桌面框架已更换（Electron -> Tauri）。
// 1.x 的更新器不能静默安装这种包：安装器行为、安装目录、卸载方式全变了，
// 后台无提示跨代安装一旦失败，用户既不知道发生了什么也没有回退手段。
// 因此只报"有新版本"+ 说明，实际安装交给用户在发布页手动完成。
const MIGRATION_NOTE = '【需要手动安装】本版更换了桌面框架，安装包从约 83MB 降到约 10MB。'
  + '为安全起见不再自动下载安装，请点"在 GitHub 查看"手动下载安装包；'
  + '安装过程会自动卸载旧版，本地数据在 %APPDATA%\\Something，不会丢失。'
function majorOf(version) {
  const v = parseVersion(version)
  return v ? v.nums[0] : 0
}
function isGenerationShift(version) {
  return majorOf(version) >= 2
}

// 从发布资产里挑 Windows 安装包：优先与版本同名的 Something-Setup-*.exe
function pickAsset(rel, version) {
  const assets = Array.isArray(rel.assets) ? rel.assets : []
  const exe = assets.filter(function (a) {
    return a && a.name && /\.exe$/i.test(a.name) && a.browser_download_url
  })
  if (!exe.length) return null
  const want = 'Something-Setup-' + version + '.exe'
  function score(name) {
    let s = 0
    if (name === want) s += 100
    if (/Something-Setup/i.test(name)) s += 20
    if (/x64|amd64/i.test(name)) s += 5
    if (/arm64/i.test(name)) s -= 5
    return s
  }
  exe.sort(function (a, b) { return score(b.name) - score(a.name) })
  const picked = exe[0]
  return { name: picked.name, url: picked.browser_download_url, size: Number(picked.size) || 0 }
}

// 读 GitHub 最新正式发布；超时或非 2xx 直接抛错，由 IPC 层转成结构化错误
async function fetchLatestRelease(current) {
  const controller = new AbortController()
  const timer = setTimeout(function () { controller.abort() }, TIMEOUT_MS)
  try {
    const res = await fetch(endpoints().latestApi, {
      headers: {
        'user-agent': 'Something/' + current,
        accept: 'application/vnd.github+json'
      },
      signal: controller.signal,
      redirect: 'follow'
    })
    if (res.status === 404) return null
    if (!res.ok) throw new Error('HTTP_' + res.status)
    return await res.json()
  } finally {
    clearTimeout(timer)
  }
}

// 检查更新：返回当前版本、最新版本、是否有更新、发布页地址
async function check() {
  const current = app.getVersion()
  const out = {
    current: current,
    latest: null,
    hasUpdate: false,
    migrated: false,
    url: RELEASES_URL,
    repo: REPO_URL,
    name: null,
    publishedAt: null,
    notes: '',
    asset: null,
    noRelease: false,
    checkedAt: Date.now()
  }
  try {
    const rel = await fetchLatestRelease(current)
    if (!rel) {
      out.noRelease = true
      return out
    }
    const tag = String(rel.tag_name || '')
    out.latest = tag.replace(/^v/i, '')
    out.name = rel.name || tag
    out.publishedAt = rel.published_at || null
    out.url = rel.html_url || RELEASES_URL
    out.notes = String(rel.body || '').slice(0, 4000)
    out.hasUpdate = isNewer(out.latest, current)
    out.migrated = isGenerationShift(out.latest)
    if (out.migrated) {
      // 换代包：只提示有新版本，不给可安装资产，避免静默跨代安装
      out.asset = null
      out.notes = MIGRATION_NOTE + (out.notes ? '\n\n' + out.notes : '')
    } else {
      out.asset = out.hasUpdate ? pickAsset(rel, out.latest) : null
    }
    logger.info('update', 'check_ok', { current: current, latest: out.latest, hasUpdate: out.hasUpdate, migrated: out.migrated, asset: out.asset && out.asset.name })
    return out
  } catch (e) {
    logger.warn('update', 'check_failed', { current: current, message: e && e.message })
    throw e
  }
}

/* ---------- 自动更新：下载安装包并启动安装 ---------- */

// 安装包只从白名单域下载；302 后的 objects.githubusercontent.com /
// release-assets.githubusercontent.com 也要放行，但其他域一律拒绝。
const MIN_ASSET_BYTES = 1024 * 1024

// 同一时刻只允许一个下载任务；状态推给所有窗口，渲染层据此显示进度
let job = null

function safeVersion(v) {
  const s = String(v == null ? '' : v).replace(/[^0-9A-Za-z.-]/g, '')
  return s || 'latest'
}

function status() {
  if (!job) return { state: 'idle', version: null, percent: 0, received: 0, total: 0 }
  const out = {
    state: job.state,
    version: job.version || null,
    percent: job.percent,
    received: job.received,
    total: job.total
  }
  if (job.message) out.message = job.message
  return out
}

function emitStatus(emit) {
  if (typeof emit === 'function') emit(status())
}

function updateTarget(version) {
  const dir = path.join(app.getPath('temp'), 'something-update')
  fs.mkdirSync(dir, { recursive: true })
  return { dir: dir, file: path.join(dir, 'Something-Setup-' + safeVersion(version) + '.exe') }
}

function isLoopbackHost(name) {
  return name === '127.0.0.1' || name === 'localhost' || name === '::1'
}

// 纯函数便于单测：https 走白名单；http 只有开发期显式放开且目标是回环地址时才允许
function hostAllowedWith(hosts, raw, allowHttp) {
  try {
    const u = new URL(raw)
    if (u.protocol === 'http:') {
      if (!allowHttp || !isLoopbackHost(u.hostname)) return false
    } else if (u.protocol !== 'https:') {
      return false
    }
    return hosts.some(function (h) { return u.hostname === h || u.hostname.endsWith('.' + h) })
  } catch (e) {
    return false
  }
}

function hostAllowed(raw) {
  const ep = endpoints()
  return hostAllowedWith(ep.hosts, raw, ep.allowHttp)
}

// 流式下载到临时目录：进度按 150ms 节流推送，完成后校验大小与 MZ 头再改名
async function downloadAsset(asset, version, onProgress) {
  if (!hostAllowed(asset.url)) throw new Error('下载地址不在 GitHub 域内')
  const res = await fetch(asset.url, {
    headers: { 'user-agent': 'Something/' + app.getVersion(), accept: 'application/octet-stream' },
    redirect: 'follow'
  })
  if (!res.ok) throw new Error('下载失败：HTTP ' + res.status)
  if (!hostAllowed(res.url)) throw new Error('下载被重定向到非 GitHub 域')
  if (!res.body) throw new Error('下载失败：响应没有内容')
  const total = Number(asset.size) || Number(res.headers.get('content-length')) || 0
  if (total && total < MIN_ASSET_BYTES) throw new Error('安装包大小异常')
  const target = updateTarget(version)
  const tmp = target.file + '.part'
  let received = 0
  let lastAt = 0
  const meter = new Transform({
    transform: function (chunk, _enc, cb) {
      received += chunk.length
      const now = Date.now()
      if (now - lastAt >= 150) {
        lastAt = now
        onProgress(total ? Math.min(99, Math.floor((received / total) * 100)) : 0, received, total)
      }
      cb(null, chunk)
    }
  })
  try {
    await pipeline(Readable.fromWeb(res.body), meter, fs.createWriteStream(tmp))
  } catch (e) {
    fs.rmSync(tmp, { force: true })
    throw new Error('下载中断：' + ((e && e.message) || '网络错误'))
  }
  if (total && received !== total) {
    fs.rmSync(tmp, { force: true })
    throw new Error('安装包大小与发布信息不一致')
  }
  if (received < MIN_ASSET_BYTES) {
    fs.rmSync(tmp, { force: true })
    throw new Error('安装包过小，可能下载到了错误页面')
  }
  const fd = fs.openSync(tmp, 'r')
  const head = Buffer.alloc(2)
  try { fs.readSync(fd, head, 0, 2, 0) } finally { fs.closeSync(fd) }
  if (head.toString('latin1') !== 'MZ') {
    fs.rmSync(tmp, { force: true })
    throw new Error('下载内容不是 Windows 安装程序')
  }
  fs.renameSync(tmp, target.file)
  return target.file
}

// 开始下载：同步置为 downloading 并立即推一次状态，后续进度由下载器推送
function start(info, emit) {
  if (job && (job.state === 'downloading' || job.state === 'ready' || job.state === 'installing')) return status()
  if (info && info.migrated) throw new Error('该版本需要手动安装，请在发布页下载安装包')
  const asset = info && info.asset
  if (!asset) throw new Error('该版本没有可下载的安装包')
  job = {
    state: 'downloading',
    version: info.latest || '',
    percent: 0,
    received: 0,
    total: Number(asset.size) || 0,
    file: null,
    message: ''
  }
  emitStatus(emit)
  downloadAsset(asset, job.version, function (percent, received, total) {
    if (!job || job.state !== 'downloading') return
    job.percent = percent
    job.received = received
    job.total = total
    emitStatus(emit)
  }).then(function (file) {
    job.state = 'ready'
    job.percent = 100
    job.received = job.total || job.received
    job.file = file
    logger.info('update', 'download_ok', { version: job.version, file: file })
    emitStatus(emit)
  }).catch(function (e) {
    job.state = 'error'
    job.message = (e && e.message) || '下载失败'
    logger.warn('update', 'download_failed', { version: job.version, message: job.message })
    emitStatus(emit)
  })
  return status()
}

// 静默安装参数：assisted 安装器只有带 --force-run 才会在装完后重新启动应用，
// --updated 让它按升级路径处理（保留数据、不重建快捷方式）。抽成纯函数便于无头测试断言。
const INSTALL_ARGS = ['/S', '--updated', '--force-run']
function installCommand(file) {
  return { file: file, args: INSTALL_ARGS.slice(), options: { detached: true, stdio: 'ignore', windowsHide: true } }
}

// 静默安装并退出：安装程序分离启动，等它接管后再 close，避免占用安装目录
function install(emit) {
  if (!app.isPackaged) {
    const e = new Error('开发模式不执行自动安装')
    e.code = 'NOT_PACKAGED'
    throw e
  }
  if (!job || job.state !== 'ready' || !job.file) throw new Error('没有已下载的安装包')
  job.state = 'installing'
  emitStatus(emit)
  // --updated 让安装器按升级路径处理，--force-run 让它在静默安装结束后重新启动应用
  const cmd = installCommand(job.file)
  const child = spawn(cmd.file, cmd.args, cmd.options)
  child.unref()
  logger.info('update', 'install_start', { version: job.version })
  setTimeout(function () { app.quit() }, 700)
  return true
}

module.exports = {
  // 只给 scripts/headless-update-service.cjs 使用，不暴露到 IPC
  __test: {
    resolveEndpoints: resolveEndpoints,
    hostAllowedWith: hostAllowedWith,
    isGenerationShift: isGenerationShift,
    installCommand: installCommand,
    // 测试用：清掉端点缓存与下载任务，便于在同一进程里依次跑多组场景
    reset: function () { cachedEndpoints = null; job = null }
  },
  check: check,
  current: function () { return app.getVersion() },
  status: status,
  start: start,
  install: install
}
