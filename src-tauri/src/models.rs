// 数据模型,镜像 electron/types.ts。serde camelCase 与前端字段对齐。
// 新数据模型(device_map/cooldown/credits 等)移植自参考项目 models.rs。

use serde::{Deserialize, Serialize};

/// 账号来源:desktop = 从 TRAE 桌面实例导入(DPAPI 加密完整凭据 + 多开);
/// jwt = 手动录入的 JWT + refresh_token(参考模式,伪设备 ID + ExchangeToken 自动刷新)。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum AccountSource {
    #[default]
    Desktop,
    Jwt,
}

/// 账号(完整,含加密凭据,仅用于本地存储与内部逻辑)
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub cookie: String,
    pub created_at: i64,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub last_checkin_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub last_checkin_result: Option<String>, // "success" | "failed" | "pending"
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub last_checkin_message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub points: Option<i64>,
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub desktop_user_id: Option<String>,
    /// DPAPI 加密后的 Credential JSON(base64)。仅在本地存储中流转。
    #[serde(default)]
    pub encrypted_credential: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub credential_status: Option<String>, // "valid" | "expiring" | "expired"
    /// 多开实例的独立 data-dir 路径(%APPDATA%\TRAE SOLO CN_{userId}),首次多开时生成并回写
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub data_dir: Option<String>,
    /// 多开实例的机器码(每实例独立 UUID,不动系统注册表)
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub machine_id: Option<String>,
    /// access token 到期时间(毫秒时间戳,随凭据持久化,供列表直接展示)
    #[serde(default)]
    pub expires_at: Option<i64>,
    /// refresh token 到期时间(毫秒时间戳)
    #[serde(default)]
    pub refresh_expires_at: Option<i64>,
    // ===== 参考模式新增字段(jwt 账号 / 展示态,全部 default 保证旧数据兼容) =====
    #[serde(default)]
    pub source: AccountSource,
    /// jwt 账号的 user_id(desktop 账号沿用 desktop_user_id)
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub user_id: Option<String>,
    /// DPAPI 加密的 JwtCredential JSON(base64)。仅在本地存储中流转。
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub encrypted_jwt: Option<String>,
    // —— 以下为展示态,由 get_accounts 从各 JSON 合并填充,持久化便于前端直接读 ——
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub jwt_exp_timestamp: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub jwt_status: Option<String>, // "ok" | "warn" | "expired" | "unknown"
    #[serde(default)]
    pub has_refresh_token: bool,
    #[serde(default)]
    pub jwt_auto_refresh: bool,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub remaining_credits: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub credits_expire_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub device_id_masked: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub cooldown_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub cooldown_until: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub cooldown_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub checked_today: Option<bool>,
    /// 用途/项目标签(手动维护,如「Anki分析」「视频下载器」)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// 账号备注/个人感受,最长 2000 字
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// 账号(脱敏,返回前端)。不含加密凭据。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicAccount {
    pub id: String,
    pub name: String,
    pub cookie: String,
    pub created_at: i64,
    pub last_checkin_at: Option<i64>,
    pub last_checkin_result: Option<String>,
    pub last_checkin_message: Option<String>,
    pub points: Option<i64>,
    pub enabled: bool,
    pub desktop_user_id: Option<String>,
    pub credential_status: Option<String>,
    pub data_dir: Option<String>,
    pub machine_id: Option<String>,
    pub expires_at: Option<i64>,
    pub refresh_expires_at: Option<i64>,
    /// 实例是否仍登录(storage.json 里 iCubeAuthInfo 存在且非空);目录缺失/读取失败为 None
    pub instance_logged_in: Option<bool>,
    pub source: AccountSource,
    pub user_id: Option<String>,
    pub jwt_exp_timestamp: Option<i64>,
    pub jwt_status: Option<String>,
    pub has_refresh_token: bool,
    pub jwt_auto_refresh: bool,
    pub remaining_credits: Option<f64>,
    pub credits_expire_at: Option<i64>,
    pub device_id_masked: Option<String>,
    pub cooldown_type: Option<String>,
    pub cooldown_until: Option<i64>,
    pub cooldown_reason: Option<String>,
    pub checked_today: Option<bool>,
    pub tags: Vec<String>,
    /// 账号备注(最长 2000 字,无备注为 None)
    pub note: Option<String>,
}

impl From<Account> for PublicAccount {
    fn from(a: Account) -> Self {
        Self {
            id: a.id,
            name: a.name,
            cookie: a.cookie,
            created_at: a.created_at,
            last_checkin_at: a.last_checkin_at,
            last_checkin_result: a.last_checkin_result,
            last_checkin_message: a.last_checkin_message,
            points: a.points,
            enabled: a.enabled,
            desktop_user_id: a.desktop_user_id,
            credential_status: a.credential_status,
            data_dir: a.data_dir,
            machine_id: a.machine_id,
            expires_at: a.expires_at,
            refresh_expires_at: a.refresh_expires_at,
            instance_logged_in: None,
            source: a.source,
            user_id: a.user_id,
            jwt_exp_timestamp: a.jwt_exp_timestamp,
            jwt_status: a.jwt_status,
            has_refresh_token: a.has_refresh_token,
            jwt_auto_refresh: a.jwt_auto_refresh,
            remaining_credits: a.remaining_credits,
            credits_expire_at: a.credits_expire_at,
            device_id_masked: a.device_id_masked,
            cooldown_type: a.cooldown_type,
            cooldown_until: a.cooldown_until,
            cooldown_reason: a.cooldown_reason,
            checked_today: a.checked_today,
            tags: a.tags,
            note: a.note,
        }
    }
}

/// 账号打开事件(account_activity.json):用于「账号活动」页的最近打开/次数/时间线
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityEvent {
    pub account_id: String,
    #[serde(default)]
    pub desktop_user_id: Option<String>,
    /// 毫秒时间戳
    pub at: i64,
    /// 入口:"card"(账号卡片) | "tray"(托盘) | "launch"(其它)
    pub entry: String,
    /// 实例关闭时间(毫秒)。拿不到时为 None(旧事件恒为 None)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_at: Option<i64>,
    /// 打开瞬间的账号标签快照;旧事件为空数组
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags_snapshot: Vec<String>,
    /// 该次打开的一句话记录(用户手写,最长 500 字)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// 关闭实例时自动记录的最近活跃工作区路径(用户未手写备注时的兜底线索)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_project: Option<String>,
}

/// 账号打开事件文件
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AccountActivityFile {
    #[serde(default)]
    pub events: Vec<ActivityEvent>,
}

/// 签到日志
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckinLog {
    pub id: String,
    pub account_id: String,
    pub account_name: String,
    pub time: i64,
    pub result: String, // "success" | "failed"
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub points_gained: Option<i64>,
}

/// 应用设置(仅 desktop 模式相关字段)
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub auto_checkin: bool,
    pub checkin_time: String, // "HH:mm"
    pub retry_count: u32,
    pub retry_delay: u32, // 秒
    /// 自动签到(定时)时账号间的执行间隔(分钟),最短 3
    #[serde(default = "default_checkin_interval")]
    pub auto_checkin_interval_min: u32,
    pub notify_on_success: bool,
    pub notify_on_failed: bool,
    pub launch_at_login: bool,
    /// 每日自动积分快照:到点自动刷新余额并重写当日快照,解决跨零点消耗归因
    #[serde(default = "default_snapshot_enabled")]
    pub credits_snapshot_enabled: bool,
    /// 自动快照时间 "HH:mm",默认 23:55
    #[serde(default = "default_snapshot_time")]
    pub credits_snapshot_time: String,
    /// 到期自动续期:剩余时间不足阈值时自动启动实例换取新 token
    #[serde(default = "default_auto_renew_enabled")]
    pub auto_renew_enabled: bool,
    /// 触发阈值(小时):剩余时间小于它才处理,默认 26
    #[serde(default = "default_auto_renew_threshold_hours")]
    pub auto_renew_threshold_hours: i64,
    /// 允许续期时段起 "HH:mm",默认 08:00
    #[serde(default = "default_auto_renew_start")]
    pub auto_renew_start: String,
    /// 允许续期时段止 "HH:mm",默认 22:00
    #[serde(default = "default_auto_renew_end")]
    pub auto_renew_end: String,
}

fn default_auto_renew_enabled() -> bool {
    true
}

fn default_auto_renew_threshold_hours() -> i64 {
    26
}

fn default_auto_renew_start() -> String {
    "08:00".into()
}

fn default_auto_renew_end() -> String {
    "22:00".into()
}

fn default_checkin_interval() -> u32 {
    15
}

fn default_snapshot_enabled() -> bool {
    true
}

fn default_snapshot_time() -> String {
    "23:55".into()
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            auto_checkin: false,
            checkin_time: "08:00".into(),
            retry_count: 3,
            retry_delay: 60,
            auto_checkin_interval_min: default_checkin_interval(),
            notify_on_success: true,
            notify_on_failed: true,
            launch_at_login: false,
            credits_snapshot_enabled: true,
            credits_snapshot_time: "23:55".into(),
            auto_renew_enabled: default_auto_renew_enabled(),
            auto_renew_threshold_hours: default_auto_renew_threshold_hours(),
            auto_renew_start: default_auto_renew_start(),
            auto_renew_end: default_auto_renew_end(),
        }
    }
}

/// 设置的部分更新(前端 saveSettings 传 partial)
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartialAppSettings {
    #[serde(default)]
    pub auto_checkin: Option<bool>,
    #[serde(default)]
    pub checkin_time: Option<String>,
    #[serde(default)]
    pub retry_count: Option<u32>,
    #[serde(default)]
    pub retry_delay: Option<u32>,
    #[serde(default)]
    pub auto_checkin_interval_min: Option<u32>,
    #[serde(default)]
    pub notify_on_success: Option<bool>,
    #[serde(default)]
    pub notify_on_failed: Option<bool>,
    #[serde(default)]
    pub launch_at_login: Option<bool>,
    #[serde(default)]
    pub credits_snapshot_enabled: Option<bool>,
    #[serde(default)]
    pub credits_snapshot_time: Option<String>,
    #[serde(default)]
    pub auto_renew_enabled: Option<bool>,
    #[serde(default)]
    pub auto_renew_threshold_hours: Option<i64>,
    #[serde(default)]
    pub auto_renew_start: Option<String>,
    #[serde(default)]
    pub auto_renew_end: Option<String>,
}

impl AppSettings {
    /// 用 partial 覆盖现有设置
    pub fn merge(&mut self, p: PartialAppSettings) {
        if let Some(v) = p.auto_checkin {
            self.auto_checkin = v;
        }
        if let Some(v) = p.checkin_time {
            self.checkin_time = v;
        }
        if let Some(v) = p.retry_count {
            self.retry_count = v;
        }
        if let Some(v) = p.retry_delay {
            self.retry_delay = v;
        }
        if let Some(v) = p.auto_checkin_interval_min {
            // 最短 3 分钟
            self.auto_checkin_interval_min = v.max(3);
        }
        if let Some(v) = p.notify_on_success {
            self.notify_on_success = v;
        }
        if let Some(v) = p.notify_on_failed {
            self.notify_on_failed = v;
        }
        if let Some(v) = p.launch_at_login {
            self.launch_at_login = v;
        }
        if let Some(v) = p.credits_snapshot_enabled {
            self.credits_snapshot_enabled = v;
        }
        if let Some(v) = p.credits_snapshot_time {
            // 合法性统一在命令层校验,这里原样写入
            self.credits_snapshot_time = v;
        }
        if let Some(v) = p.auto_renew_enabled {
            self.auto_renew_enabled = v;
        }
        if let Some(v) = p.auto_renew_threshold_hours {
            self.auto_renew_threshold_hours = v;
        }
        if let Some(v) = p.auto_renew_start {
            self.auto_renew_start = v;
        }
        if let Some(v) = p.auto_renew_end {
            self.auto_renew_end = v;
        }
    }
}

/// TRAE 桌面凭证(内部,不序列化到前端)
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Credential {
    pub token: String,
    pub refresh_token: String,
    pub expires_at: i64, // 毫秒时间戳
    pub refresh_expires_at: i64,
    pub device_id: String,
    pub machine_id: String,
    pub private_key_pem: String,
    pub public_key_pem: String,
    pub user_id: String,
    pub account_name: String,
    pub host: String,
    /// 账号邮箱(多开写 storage.json 用,从桌面凭据 account 提取)
    #[serde(default)]
    pub email: Option<String>,
    /// 头像 URL(多开写 storage.json 用)
    #[serde(default)]
    pub avatar_url: Option<String>,
    /// 区域("CN"/"SG",多开写 storage.json 用,从 userRegion 或 host 推断)
    #[serde(default)]
    pub region: Option<String>,
}

impl Credential {
    /// 空占位凭据:宽松回读目录登录信息时的兜底(缺失字段补空值)
    pub fn empty() -> Self {
        Self {
            token: String::new(),
            refresh_token: String::new(),
            expires_at: 0,
            refresh_expires_at: 0,
            device_id: String::new(),
            machine_id: String::new(),
            private_key_pem: String::new(),
            public_key_pem: String::new(),
            user_id: String::new(),
            account_name: String::new(),
            host: String::new(),
            email: None,
            avatar_url: None,
            region: None,
        }
    }
}

/// JWT 账号的凭据(内部,不序列化到前端)。DPAPI 加密后存 Account.encrypted_jwt。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JwtCredential {
    pub jwt: String, // 完整值(可能带 "Cloud-IDE-JWT " 前缀)
    #[serde(default)]
    pub refresh_token: Option<String>,
}

/// 签到结果
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckinResult {
    pub success: bool,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub points: Option<i64>,
}

/// 积分查询结果
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PointsResult {
    pub success: bool,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_points: Option<i64>,
}

/// 多开启动结果
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchResult {
    pub data_dir: String,
    pub machine_id: String,
    pub launched: bool,
}

/// 凭证状态
pub fn credential_status(expires_at: i64, now_ms: i64) -> &'static str {
    if expires_at <= now_ms {
        "expired"
    } else if expires_at - now_ms <= 15 * 60 * 1000 {
        "expiring"
    } else {
        "valid"
    }
}

// ===== 参考式新数据模型(device_map / cooldowns / credits) =====

use std::collections::HashMap;

/// 单个账号的稳定伪设备身份(device_map.json 条目)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceEntry {
    pub device_id: String,        // 15 位数字
    pub market_user_id: String,   // UUIDv4
    pub session_id: String,       // 64 位 hex
    #[serde(default)]
    pub created: String,
    #[serde(default = "default_device_gen")]
    pub gen: u32,
}

fn default_device_gen() -> u32 {
    2
}

pub type DeviceMap = HashMap<String, DeviceEntry>;

/// 单个账号的冷却状态(account_cooldowns.json 条目)
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CooldownEntry {
    #[serde(rename = "type", default)]
    pub error_type: String, // PlanLimit | SoftRate | SessionDead | NotFound | Server | Client | BusinessError | Unknown
    #[serde(default)]
    pub until: i64, // Unix 秒;SessionDead=9999999999 表示永久
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub error_count: i32,
}

/// 冷却状态文件:account_cooldowns.json
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AccountCooldownsFile {
    #[serde(default)]
    pub cooldowns: HashMap<String, CooldownEntry>,
    #[serde(default)]
    pub updated_at: Option<String>,
}

/// 单条积分历史(credits_history.json)
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CreditRecord {
    pub date: String, // "YYYY-MM-DD"
    pub user_id: String,
    pub credits: i64,
    #[serde(default)]
    pub delta: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CreditsFile {
    pub records: Vec<CreditRecord>,
}

/// 每日积分快照(credits_daily.json,积分看板三线趋势数据源)
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CreditsDailySnapshot {
    pub date: String,
    pub total: f64,
    pub earned: f64,
    pub consumed: f64,
    /// 当日各账号余额快照(uid -> 余额);旧数据无此字段,按账号算消耗时缺失即按旧算法
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub per_account: Option<std::collections::BTreeMap<String, f64>>,
    /// 该条 consumed 是否由旧算法(净值绝对值)得出
    #[serde(default)]
    pub consumed_legacy: bool,
    /// 本应用记录入账(签到 + 今日购买),与 earned 同义;旧快照无此字段,读入为 None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub earned_recorded: Option<f64>,
    /// 余额观测入账:昨日已存在账号的 max(0, 今日余额 − 昨日余额) 之和(新号排除)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub earned_observed: Option<f64>,
    /// 当日各账号最早到期秒(uid -> 秒);旧快照读入为 None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub per_account_expire: Option<std::collections::BTreeMap<String, i64>>,
    /// 当日各号「已过期未用额度」之和(TRAE 到期不扣余额,仍计入 total 的虚账);旧快照读入为 None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expired: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CreditsDailyFile {
    #[serde(default)]
    pub snapshots: Vec<CreditsDailySnapshot>,
}

/// 最近一次签到批次摘要(checkin_summary.json,供 checked_today 判定)
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CheckinSummary {
    #[serde(default)]
    pub time: Option<String>,
    #[serde(default)]
    pub results: Vec<serde_json::Value>,
    #[serde(default)]
    pub total_ok: i32,
    #[serde(default)]
    pub already: i32,
    #[serde(default)]
    pub failed: i32,
}

/// 剩余积分缓存(remaining_credits.json):user_id -> 剩余积分 / 最早过期时间
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RemainingCreditsFile {
    #[serde(default)]
    pub credits: HashMap<String, f64>,
    #[serde(default)]
    pub expire_times: HashMap<String, i64>,
    #[serde(default)]
    pub updated_at: Option<String>,
}

/// UI 偏好(ui_state.json):视图记忆与主题记忆。
/// 本机 WebView2 的 localStorage 无法跨进程保留,故改由后端落盘。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UiState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity_view: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
}

/// 按账号可归属消耗累计(仅统计逐日 per_account 齐全的可归属日)
#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ConsumedByUidHistory {
    pub from_date: Option<String>,
    pub to_date: Option<String>,
    pub attributable_days: usize,
    pub missing_days: usize,
    pub total: std::collections::BTreeMap<String, f64>,
    pub monthly:
        std::collections::BTreeMap<String, std::collections::BTreeMap<String, f64>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 向后兼容命门:现网旧 settings(无快照字段)读入后必须拿到默认值
    #[test]
    fn legacy_settings_get_snapshot_defaults() {
        let legacy = r#"{"autoCheckin":true,"checkinTime":"08:03","retryCount":3,"retryDelay":60,"autoCheckinIntervalMin":10,"notifyOnSuccess":true,"notifyOnFailed":true,"launchAtLogin":false}"#;
        let s: AppSettings = serde_json::from_str(legacy).unwrap();
        assert!(s.credits_snapshot_enabled, "默认开启自动快照");
        assert_eq!(s.credits_snapshot_time, "23:55", "默认 23:55");
        assert_eq!(s.checkin_time, "08:03", "旧字段照常解析");
    }

    /// 只传快照时间时:只改时间,不动开关
    #[test]
    fn partial_settings_time_only_keeps_switch() {
        let mut s = AppSettings::default();
        s.credits_snapshot_enabled = false;
        let p: PartialAppSettings =
            serde_json::from_str(r#"{"creditsSnapshotTime":"21:30"}"#).unwrap();
        s.merge(p);
        assert!(!s.credits_snapshot_enabled, "只传时间不得改动开关");
        assert_eq!(s.credits_snapshot_time, "21:30");
    }

    /// 旧事件(无 closedAt/tagsSnapshot 字段)必须能读入:closed_at=None、tags_snapshot 为空
    #[test]
    fn activity_event_legacy_without_new_fields_deserializes() {
        let legacy = r#"{"accountId":"a1","desktopUserId":"u1","at":1730000000000,"entry":"card"}"#;
        let e: ActivityEvent = serde_json::from_str(legacy).unwrap();
        assert_eq!(e.account_id, "a1");
        assert_eq!(e.at, 1730000000000);
        assert!(e.closed_at.is_none(), "旧事件 closedAt 为 None");
        assert!(e.tags_snapshot.is_empty(), "旧事件标签快照为空数组");
    }

    /// 只传开关时:时间保持原值
    #[test]
    fn partial_settings_switch_only_keeps_time() {
        let mut s = AppSettings::default();
        let p: PartialAppSettings =
            serde_json::from_str(r#"{"creditsSnapshotEnabled":false}"#).unwrap();
        s.merge(p);
        assert!(!s.credits_snapshot_enabled);
        assert_eq!(s.credits_snapshot_time, "23:55", "只传开关不得改动时间");
    }
}
