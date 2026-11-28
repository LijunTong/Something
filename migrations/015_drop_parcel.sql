-- 015：移除「快递/物流」功能。
-- 该功能从未有可用的免费数据源，且新版本不再提供入口，直接把两张表与相关设置清掉。
DROP TABLE IF EXISTS parcel_track;
DROP TABLE IF EXISTS parcel;
