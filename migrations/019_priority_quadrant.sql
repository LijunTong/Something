-- 019：待办 / 项目任务的优先级由「高/中/低」改为四象限语义（重要 × 紧急）。
-- 旧的 高/中/低 一次性映射；映射不可逆，升级前建议「设置 → 数据与存储 → 立即备份」。
-- 中→重要不紧急、高→紧急且重要、低→不紧急不重要；「紧急不重要」没有历史来源，只由用户新选或拖拽产生。
UPDATE todo SET priority = CASE priority
  WHEN '高' THEN '紧急且重要'
  WHEN '中' THEN '重要不紧急'
  WHEN '低' THEN '不紧急不重要'
  ELSE priority END
WHERE priority IN ('高', '中', '低');

UPDATE project_task SET priority = CASE priority
  WHEN '高' THEN '紧急且重要'
  WHEN '中' THEN '重要不紧急'
  WHEN '低' THEN '不紧急不重要'
  ELSE priority END
WHERE priority IN ('高', '中', '低');
