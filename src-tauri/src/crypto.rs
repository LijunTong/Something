// 备份加密：AES-256-GCM + PBKDF2-HMAC-SHA256。
//
// 只服务「数据与存储」里的加密备份：把整份备份 JSON 当成一个字符串加密，再包一层信封。
// 不兼容 Electron 版（1.0.x）的旧加密包格式——那个格式已经没人用了，遇到就直接报错，
// 免得「看起来能恢复、其实只恢复了一半」。
use crate::db::ApiError;
use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};

/// 信封魔数。版本号写进魔数里，将来换参数（迭代次数、AAD）时可以并存。
pub const MAGIC: &str = "SOMETHING-BACKUP-ENC-2";
const AAD: &[u8] = MAGIC.as_bytes();
/// PBKDF2 迭代次数：笔记本上约 60–120ms，够挡住离线爆破又不至于让用户等。
const ITERATIONS: u32 = 210_000;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;

pub fn is_encrypted(v: &Value) -> bool {
    v.get("magic").and_then(|m| m.as_str()) == Some(MAGIC)
}

/// 是否是「加密备份」（含历史 Electron 的加密魔数），仅用于给出更准确的错误提示。
pub fn looks_encrypted(v: &Value) -> bool {
    let magic = v.get("magic").and_then(|m| m.as_str()).unwrap_or_default();
    magic == MAGIC || magic.contains("-ENC-") || magic == "SOMETHING-BACKUP-ENC-1"
}

/// 把明文（整份备份 JSON 字符串）封成信封对象。
pub fn seal(plain: &str, password: &str) -> Result<Value, ApiError> {
    if password.is_empty() {
        return Err(ApiError::new("BACKUP_PASSWORD_REQUIRED", "请填写备份密码"));
    }
    let mut salt = [0u8; SALT_LEN];
    let mut nonce_bytes = [0u8; NONCE_LEN];
    rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut salt);
    rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut nonce_bytes);

    let key = derive(password, &salt);
    let cipher = Aes256Gcm::new(&key.into());
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ciphertext = cipher
        .encrypt(nonce, Payload { msg: plain.as_bytes(), aad: AAD })
        .map_err(|_| ApiError::new("BACKUP_ENCRYPT_FAILED", "加密失败".to_string()))?;

    Ok(json!({
        "magic": MAGIC,
        "encrypted": true,
        "cipher": "AES-256-GCM",
        "kdf": {
            "algo": "PBKDF2-HMAC-SHA256",
            "iterations": ITERATIONS,
            "salt": STANDARD.encode(salt),
        },
        "nonce": STANDARD.encode(nonce_bytes),
        // at 让「从备份恢复」弹窗能显示备份时间；createdAt 保留给将来的列表/审计用
        "at": crate::util::now_ms(),
        "createdAt": crate::util::now_ms(),
        "payload": STANDARD.encode(ciphertext),
    }))
}

/// 解信封，返回明文备份 JSON 字符串。
pub fn open(env: &Value, password: &str) -> Result<String, ApiError> {
    if !is_encrypted(env) {
        return Err(ApiError::new("BACKUP_ENCRYPTED_INVALID", "这不是加密备份"));
    }
    if password.is_empty() {
        return Err(ApiError::new("BACKUP_PASSWORD_REQUIRED", "请填写备份密码"));
    }
    let decode = |s: &str| {
        STANDARD
            .decode(s)
            .map_err(|_| ApiError::new("BACKUP_ENCRYPTED_INVALID", "加密备份格式不正确"))
    };
    let salt = decode(env.get("kdf").and_then(|k| k.get("salt")).and_then(|v| v.as_str()).unwrap_or_default())?;
    let nonce_bytes = decode(env.get("nonce").and_then(|v| v.as_str()).unwrap_or_default())?;
    let payload = decode(env.get("payload").and_then(|v| v.as_str()).unwrap_or_default())?;
    if salt.len() != SALT_LEN || nonce_bytes.len() != NONCE_LEN || payload.is_empty() {
        return Err(ApiError::new("BACKUP_ENCRYPTED_INVALID", "加密备份的字段不完整"));
    }
    // 迭代次数以信封里写的为准，方便将来调高而不破坏旧包。
    let iterations = env
        .get("kdf")
        .and_then(|k| k.get("iterations"))
        .and_then(|v| v.as_u64())
        .unwrap_or(ITERATIONS as u64) as u32;
    let key = derive_with(password, &salt, iterations.max(10_000));
    let cipher = Aes256Gcm::new(&key.into());
    let plain = cipher
        .decrypt(Nonce::from_slice(&nonce_bytes), Payload { msg: &payload, aad: AAD })
        // GCM 认证失败 = 密码错或文件被改过，两者对用户是同一件事：密码不对。
        .map_err(|_| ApiError::new("BACKUP_PASSWORD_WRONG", "密码不正确，或备份文件已损坏"))?;
    String::from_utf8(plain).map_err(|_| ApiError::new("BACKUP_ENCRYPTED_INVALID", "解密结果不是有效文本"))
}

fn derive(password: &str, salt: &[u8]) -> [u8; 32] {
    derive_with(password, salt, ITERATIONS)
}

fn derive_with(password: &str, salt: &[u8], iterations: u32) -> [u8; 32] {
    let mut key = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(password.as_bytes(), salt, iterations, &mut key);
    key
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let plain = r#"{"magic":"EFFICIENCY-BACKUP-1","tables":{}}"#;
        let env = seal(plain, "correct horse").expect("seal");
        assert!(is_encrypted(&env));
        assert_eq!(open(&env, "correct horse").expect("open"), plain);
    }

    #[test]
    fn wrong_password_and_tamper() {
        let env = seal("{}", "p@ss").expect("seal");
        let err = open(&env, "123456").unwrap_err();
        assert_eq!(err.code, "BACKUP_PASSWORD_WRONG");
        // 改一个字节也应认证失败，而不是解出垃圾
        let mut bad = env.clone();
        let payload = bad.get("payload").and_then(|v| v.as_str()).unwrap_or_default().to_string();
        let mut bytes = STANDARD.decode(payload).unwrap();
        bytes[0] ^= 0xff;
        bad["payload"] = json!(STANDARD.encode(bytes));
        assert_eq!(open(&bad, "p@ss").unwrap_err().code, "BACKUP_PASSWORD_WRONG");
    }

    #[test]
    fn empty_password_rejected() {
        assert_eq!(seal("{}", "").unwrap_err().code, "BACKUP_PASSWORD_REQUIRED");
        let env = seal("{}", "x").unwrap();
        assert_eq!(open(&env, "").unwrap_err().code, "BACKUP_PASSWORD_REQUIRED");
    }

    #[test]
    fn salt_and_nonce_are_random() {
        let a = seal("{}", "same").unwrap();
        let b = seal("{}", "same").unwrap();
        assert_ne!(a["nonce"], b["nonce"]);
        assert_ne!(a["kdf"]["salt"], b["kdf"]["salt"]);
        assert_ne!(a["payload"], b["payload"]);
    }
}
