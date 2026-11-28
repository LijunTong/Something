-- 016：清掉 015 之后仍然残留的快递痕迹。
-- 015 只删了表，历史通知里 module='parcel' 的行和 app_setting 里的快递分区/凭据
-- 仍会被旧的界面读到（显示成 parcel 字样或死卡片），这里一并清理。
DELETE FROM notification WHERE module = 'parcel';
DELETE FROM app_setting WHERE key = 'parcel' OR key LIKE 'parcelKey_%';
