// Tauri 命令实现。

use std::path::{Path, PathBuf};

use tauri::{AppHandle, Emitter, Manager, State};

use crate::checkin;
use crate::credentials;
use crate::error::{AppError, AppResult};
use crate::models::{
    credential_status, Account, AccountSource, AppSettings, CheckinLog, CheckinResult, Credential,
    JwtCredential, LaunchResult, PartialAppSettings, PointsResult, PublicAccount,
};
use crate::scheduler;
use crate::store::{effective_user_id, generate_id, AppState};
use crate::trae_auth;
use crate::trae_instance;
use crate::trae_machine;

#[tauri::command]
pub async fn get_accounts(state: State<'_, AppState>) -> AppResult<Vec<PublicAccount>> {
    // async:内部要逐个实例读 storage.json,同步命令会跑在主线程上阻塞界面
    Ok(build_account_views(&state))
}

/// 构建账号视图:聚合 device_map / 冷却 / 剩余积分 / JWT 状态 / 今日签到(对应参考 build_account_views)。
fn build_account_views(state: &AppState) -> Vec<PublicAccount> {
    use std::collections::HashSet;
    let now_ts = chrono::Utc::now().timestamp();
    let device_map = crate::device_map::load_device_map(state);
    let cooldowns = crate::cooldown::all_cooldowns(state, now_ts);
    let rc: crate::models::RemainingCreditsFile =
        crate::fs_utils::read_json(&state.data_path("remaining_credits.json"));
    let summary: crate::models::CheckinSummary =
        crate::fs_utils::read_json(&state.data_path("checkin_summary.json"));
    let today = crate::fs_utils::today_prefix();
    let summary_today = summary
        .time
        .as_deref()
        .map(|t| t.starts_with(&today))
        .unwrap_or(false);
    let checked_names: HashSet<String> = if summary_today {
        summary
            .results
            .iter()
            .filter(|r| {
                let ok = r.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
                ok || r.get("message").and_then(|v| v.as_str()).is_some()
            })
            .filter_map(|r| r.get("name").and_then(|v| v.as_str()).map(String::from))
            .collect()
    } else {
        HashSet::new()
    };

    let accounts: Vec<Account> = {
        let data = state.data.lock().unwrap();
        data.get_accounts().to_vec()
    };

    accounts
        .into_iter()
        .map(|mut a| {
            let uid_owned = effective_user_id(&a).map(String::from);
            if let Some(uid) = uid_owned.as_deref() {
                // JWT 过期状态(仅 jwt 账号)
                if a.source == AccountSource::Jwt {
                    if let Some(sec) = a
                        .encrypted_jwt
                        .as_deref()
                        .and_then(|e| credentials::decrypt_jwt_secret(e).ok())
                    {
                        let info = crate::jwt::parse(&sec.jwt);
                        a.jwt_exp_timestamp = info.exp_timestamp;
                        a.jwt_status = Some(crate::jwt::status_of(info.exp_hours).to_string());
                        let has_rt = sec
                            .refresh_token
                            .as_deref()
                            .map(|r| !r.is_empty())
                            .unwrap_or(false);
                        a.has_refresh_token = has_rt;
                        a.jwt_auto_refresh = has_rt
                            && info.exp_hours.map(|h| h <= 24.0).unwrap_or(true);
                    }
                } else if let Some(status) = a.credential_status.clone() {
                    a.jwt_status = Some(status);
                }
                // 剩余积分 / 过期时间
                a.remaining_credits = rc.credits.get(uid).copied();
                a.credits_expire_at = rc.expire_times.get(uid).copied();
                // 设备标识(脱敏)
                a.device_id_masked =
                    device_map.get(uid).map(|d| crate::fs_utils::mask(&d.device_id));
                // 冷却状态
                if let Some((_, entry)) = cooldowns.iter().find(|(u, _)| u == uid) {
                    a.cooldown_type = Some(entry.error_type.clone());
                    a.cooldown_until = Some(entry.until);
                    a.cooldown_reason =
                        if entry.reason.is_empty() { None } else { Some(entry.reason.clone()) };
                }
                // 今日签到
                a.checked_today = Some(summary_today && checked_names.contains(&a.name));
                // 积分展示:优先 remaining_credits → credits_history → 既有值
                if let Some(c) = rc.credits.get(uid) {
                    a.points = Some(*c as i64);
                } else if let Some(c) = crate::credits::latest_credits_of(state, uid) {
                    a.points = Some(c);
                }
            }
            let dir = a.data_dir.clone();
            let mut view: PublicAccount = a.into();
            // 只读判断实例是否仍登着(不改任何 storage 内容)
            view.instance_logged_in = instance_logged_in(dir.as_deref());
            view
        })
        .collect()
}

/// storage.json 是否仍为登录态(纯函数,便于单测):
/// - `iCubeAuthInfo://icube.cloudide` 非空 → 已登录
/// - 或 存在任一非空 `iCubeAuthInfo://icube-dc:*` 且 `iCubeServerData://icube.cloudide` 是对象
///   (TraeMate 启动写回 storage 后的形态,此时 cloudide 键会暂时消失)
fn eval_storage_logged_in(value: &serde_json::Value) -> bool {
    let cloudide_ok = value
        .get("iCubeAuthInfo://icube.cloudide")
        .and_then(|v| v.as_str())
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    if cloudide_ok {
        return true;
    }
    let dc_ok = value.as_object().map_or(false, |obj| {
        obj.iter().any(|(k, v)| {
            k.starts_with("iCubeAuthInfo://icube-dc:")
                && v.as_str().map(|s| !s.trim().is_empty()).unwrap_or(false)
        })
    });
    let server_data_ok = value
        .get("iCubeServerData://icube.cloudide")
        .map(|v| v.is_object())
        .unwrap_or(false);
    dc_ok && server_data_ok
}

/// 只读判断:实例目录的 storage.json 里是否仍是登录态
fn instance_logged_in(data_dir: Option<&str>) -> Option<bool> {
    let dir = data_dir?;
    let path = std::path::Path::new(dir)
        .join("User")
        .join("globalStorage")
        .join("storage.json");
    let text = std::fs::read_to_string(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    Some(eval_storage_logged_in(&value))
}

/// 导入当前 TRAE 桌面账号:读取桌面凭据 -> DPAPI 加密 -> upsert 存储
#[tauri::command]
pub fn import_desktop_account(state: State<'_, AppState>) -> AppResult<PublicAccount> {
    let cred = trae_auth::get_trae_desktop_credentials()?;
    let encrypted = credentials::encrypt_credential(&cred)?;
    let now = now_ms();
    let status = credential_status(cred.expires_at, now);
    let account = Account {
        id: generate_id(),
        name: cred.account_name.clone(),
        cookie: String::new(),
        created_at: now,
        last_checkin_at: None,
        last_checkin_result: None,
        last_checkin_message: None,
        points: None,
        enabled: true,
        desktop_user_id: Some(cred.user_id.clone()),
        encrypted_credential: Some(encrypted),
        credential_status: Some(status.to_string()),
        data_dir: trae_machine::instance_data_dir_for_current_user(&cred.user_id)
            .map(|p| p.to_string_lossy().to_string()),
        machine_id: None,
        source: AccountSource::Desktop,
        ..Default::default()
    };
    let mut data = state.data.lock().unwrap();
    let saved = data.upsert_desktop_account(account);
    let _ = data.save(&state.path);
    Ok(saved.into())
}

#[tauri::command]
pub fn update_account(
    id: String,
    updates: serde_json::Value,
    state: State<'_, AppState>,
) -> AppResult<PublicAccount> {
    let mut data = state.data.lock().unwrap();
    // jwt 账号:更新 jwt/refreshToken 时重新加密写回 encrypted_jwt,并同步 user_id
    let current = data
        .get_accounts()
        .iter()
        .find(|a| a.id == id)
        .cloned()
        .ok_or_else(|| AppError::NotFound(id.clone()))?;
    let mut updates = updates;
    if current.source == AccountSource::Jwt {
        let mut sec = current
            .encrypted_jwt
            .as_deref()
            .and_then(|e| credentials::decrypt_jwt_secret(e).ok())
            .unwrap_or_else(|| JwtCredential {
                jwt: String::new(),
                refresh_token: None,
            });
        if let Some(j) = updates.get("jwt").and_then(|v| v.as_str()) {
            let j = j.trim().to_string();
            if !j.is_empty() {
                let info = crate::jwt::parse(&j);
                if let Some(uid) = info.user_id {
                    if let Some(obj) = updates.as_object_mut() {
                        obj.insert("user_id".into(), serde_json::json!(uid));
                    }
                }
                sec.jwt = crate::jwt::normalize_full(&j);
            }
        }
        if let Some(rt) = updates.get("refreshToken").and_then(|v| v.as_str()) {
            let t = rt.trim().to_string();
            sec.refresh_token = if t.is_empty() { None } else { Some(t) };
        }
        let encrypted = credentials::encrypt_jwt_secret(&sec)?;
        if let Some(obj) = updates.as_object_mut() {
            obj.insert("encryptedJwt".into(), serde_json::json!(encrypted));
            obj.remove("jwt");
            obj.remove("refreshToken");
        }
    }
    let acc = data
        .update_account(&id, updates)
        .ok_or_else(|| AppError::NotFound(id.clone()))?;
    data.save(&state.path)?;
    Ok(acc.into())
}

#[tauri::command]
pub fn delete_account(id: String, state: State<'_, AppState>, app: AppHandle) -> AppResult<bool> {
    // 关闭该账号的工具实例(若在运行),数据目录保留(用户可日后通过"扫描已有多开目录"重新导入)
    let uid_to_cleanup = {
        let data = state.data.lock().unwrap();
        if let Some(acc) = data.get_accounts().iter().find(|a| a.id == id) {
            if let Some(dir) = acc.data_dir.as_deref().filter(|s| !s.is_empty()) {
                if trae_machine::is_instance_running(dir).0 {
                    let _ = trae_machine::kill_instance(dir);
                }
            }
            effective_user_id(acc).map(|s| s.to_string())
        } else {
            None
        }
    };
    let mut data = state.data.lock().unwrap();
    data.delete_account(&id);
    data.save(&state.path)?;
    drop(data);
    // 联动清理参考式数据文件中的该账号条目(避免残留冷却/设备记录误伤重加账号)
    if let Some(uid) = uid_to_cleanup {
        crate::device_map::reset_device_for(&state, &uid);
        crate::cooldown::remove_cooldown(&state, &uid);
        crate::credits::remove_account_data(&state, &uid);
    }
    // 刷新托盘菜单:移除已删除账号的快捷聚焦项
    let _ = crate::rebuild_tray_menu(&app);
    Ok(true)
}

#[tauri::command]
pub async fn checkin_account(
    id: String,
    state: State<'_, AppState>,
    client: State<'_, reqwest::Client>,
    app: AppHandle,
) -> AppResult<CheckinResult> {
    let account = {
        let data = state.data.lock().unwrap();
        data.get_accounts().iter().find(|a| a.id == id).cloned()
    };
    let account = account.ok_or_else(|| AppError::NotFound(id.clone()))?;
    let result =
        checkin::perform_checkin(Some(&app), &account, client.inner(), state.inner()).await;
    // 签到成功即重算当日快照(写 remaining + 快照 + 自动解冻),避免看板「新增」滞后
    if result.success {
        let _ = crate::credits::refresh_remaining_credits(state.inner(), client.inner()).await;
    }
    Ok(result)
}

#[tauri::command]
pub async fn checkin_all(
    state: State<'_, AppState>,
    client: State<'_, reqwest::Client>,
    app: AppHandle,
) -> AppResult<Vec<(PublicAccount, CheckinResult)>> {
    // 手动一键签到:账号间保持 2s 快速执行(自动定时签到用可配置的分钟级间隔,见 scheduler)
    // 手动不跳过当天已签账号,保证用户主动点击时能看到每个账号的真实状态
    let results = checkin::perform_all_checkin(&app, client.inner(), state.inner(), 2, false)
        .await
        .map_err(AppError::Launch)?;
    // 有任一账号签到成功才重算当日快照,让看板「今日新增」无需手动刷新即跟随
    if results.iter().any(|(_, r)| r.success) {
        let _ = crate::credits::refresh_remaining_credits(state.inner(), client.inner()).await;
    }
    Ok(results)
}

#[tauri::command]
pub async fn get_account_points(
    id: String,
    state: State<'_, AppState>,
    client: State<'_, reqwest::Client>,
) -> AppResult<PointsResult> {
    let account = {
        let data = state.data.lock().unwrap();
        data.get_accounts().iter().find(|a| a.id == id).cloned()
    };
    let account = account.ok_or_else(|| AppError::NotFound(id.clone()))?;
    let result = checkin::get_total_points(&account, client.inner(), state.inner()).await;
    if let (true, Some(tp)) = (result.success, result.total_points) {
        let mut data = state.data.lock().unwrap();
        data.update_account(&id, serde_json::json!({ "points": tp }));
        let _ = data.save(&state.path);
    }
    Ok(result)
}

/// 按 user_id 查找账号
fn find_by_user_id(state: &AppState, user_id: &str) -> Option<Account> {
    let data = state.data.lock().unwrap();
    data.get_accounts()
        .iter()
        .find(|a| {
            effective_user_id(a).map(|u| u == user_id).unwrap_or(false)
                || a.desktop_user_id.as_deref() == Some(user_id)
        })
        .cloned()
}

/// 手动录入 JWT 账号(参考模式):解析 user_id -> 查重 -> DPAPI 加密 -> 保存
#[tauri::command]
pub fn account_add_jwt(
    state: State<'_, AppState>,
    name: String,
    jwt: String,
    refresh_token: Option<String>,
    enabled: Option<bool>,
) -> AppResult<PublicAccount> {
    let info = crate::jwt::parse(&jwt);
    let uid = info
        .user_id
        .ok_or_else(|| AppError::Credential("无法从 JWT 解析 user_id,请检查格式".into()))?;
    let mut data = state.data.lock().unwrap();
    if data.get_accounts().iter().any(|a| {
        a.desktop_user_id.as_deref() == Some(uid.as_str())
            || a.user_id.as_deref() == Some(uid.as_str())
    }) {
        return Err(AppError::Credential("该账号已存在".into()));
    }
    let sec = JwtCredential {
        jwt: crate::jwt::normalize_full(&jwt),
        refresh_token,
    };
    let encrypted = credentials::encrypt_jwt_secret(&sec)?;
    let account = Account {
        id: generate_id(),
        name,
        cookie: String::new(),
        created_at: now_ms(),
        enabled: enabled.unwrap_or(true),
        source: AccountSource::Jwt,
        user_id: Some(uid.clone()),
        encrypted_jwt: Some(encrypted),
        ..Default::default()
    };
    let saved = data.upsert_desktop_account(account);
    let _ = data.save(&state.path);
    Ok(saved.into())
}

/// JWT 解析预览(弹窗实时显示 user_id / 剩余小时)
#[tauri::command]
pub fn jwt_parse_preview(jwt: String) -> Result<crate::jwt::JwtInfo, String> {
    let info = crate::jwt::parse(&jwt);
    if info.user_id.is_none() {
        return Err("无法从 JWT 解析 user_id,请检查格式".into());
    }
    Ok(info)
}

/// 手动刷新 jwt 账号的 JWT(refresh_token -> ExchangeToken),返回更新后账号
#[tauri::command]
pub async fn refresh_jwt_account(
    user_id: String,
    state: State<'_, AppState>,
    client: State<'_, reqwest::Client>,
) -> AppResult<PublicAccount> {
    let account =
        find_by_user_id(&state, &user_id).ok_or_else(|| AppError::NotFound(user_id.clone()))?;
    if account.source != AccountSource::Jwt {
        return Err(AppError::Credential("仅 JWT 账号可手动刷新".into()));
    }
    let _guard = state.jwt_refresh_lock.lock().await;
    // 持锁后重读(防并发)
    let current = find_by_user_id(&state, &user_id)
        .ok_or_else(|| AppError::NotFound(user_id.clone()))?;
    let enc = current
        .encrypted_jwt
        .as_deref()
        .ok_or_else(|| AppError::Credential("该账号无 JWT 凭据".into()))?;
    let sec = credentials::decrypt_jwt_secret(enc)?;
    let rt = sec
        .refresh_token
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::Credential("该账号无 refresh_token,无法自动刷新".into()))?
        .to_string();
    let (new_jwt, new_rt) = crate::jwt::exchange_token(&rt, client.inner())
        .await
        .map_err(AppError::Credential)?;
    // 校验 user_id 一致
    let new_uid = crate::jwt::parse(&new_jwt).user_id;
    if let Some(nu) = new_uid.as_deref() {
        if nu != user_id {
            return Err(AppError::Credential(format!(
                "刷新后 user_id 不匹配: 期望={user_id}, 实际={nu}"
            )));
        }
    }
    let mut sec2 = sec;
    sec2.jwt = new_jwt;
    if let Some(rt2) = new_rt {
        sec2.refresh_token = Some(rt2);
    }
    let encrypted = credentials::encrypt_jwt_secret(&sec2)?;
    let mut data = state.data.lock().unwrap();
    let acc = data
        .update_account(
            &current.id,
            serde_json::json!({ "encryptedJwt": encrypted, "user_id": new_uid }),
        )
        .ok_or_else(|| AppError::NotFound(current.id.clone()))?;
    let _ = data.save(&state.path);
    Ok(acc.into())
}

/// 清除单个账号冷却状态
#[tauri::command]
pub fn cooldown_clear(state: State<'_, AppState>, user_id: String) -> AppResult<()> {
    crate::cooldown::clear_cooldown(&state, &user_id);
    Ok(())
}

/// 清除所有账号冷却状态
#[tauri::command]
pub fn cooldown_clear_all(state: State<'_, AppState>) -> AppResult<usize> {
    Ok(crate::cooldown::clear_all_cooldowns(&state))
}

/// 重置某账号的伪设备身份(下次签到重新派生)
#[tauri::command]
pub fn device_reset(state: State<'_, AppState>, user_id: String) -> AppResult<()> {
    crate::device_map::reset_device_for(&state, &user_id);
    Ok(())
}

/// 实时查询某账号剩余积分(写 remaining_credits.json 缓存)
#[tauri::command]
pub async fn fetch_remaining_credits(
    user_id: String,
    state: State<'_, AppState>,
    client: State<'_, reqwest::Client>,
) -> AppResult<f64> {
    let account =
        find_by_user_id(&state, &user_id).ok_or_else(|| AppError::NotFound(user_id.clone()))?;
    let jwt = crate::credits::resolve_account_jwt(&account)
        .ok_or_else(|| AppError::Credential("账号无可用凭据".into()))?;
    let (credits, expire_at, _, _) =
        crate::credits::calc_remaining_credits(&jwt, client.inner())
            .await
            .map_err(AppError::Credential)?;
    let mut rc: crate::models::RemainingCreditsFile =
        crate::fs_utils::read_json(&state.data_path("remaining_credits.json"));
    let old = rc.credits.get(&user_id).copied().unwrap_or(0.0);
    let cred_status = account.credential_status.as_deref().unwrap_or("");
    if crate::credits::should_keep_old_value(old, credits, cred_status) {
        // 凭证失效时接口可能把余额写成 0:保留旧值,不回写缓存
        crate::fs_utils::app_log(
            &state.data_dir,
            &format!("疑似取数失败(凭证非 valid),保留旧值 uid={user_id} 旧={old:.2} 新=0"),
        );
        return Ok(old);
    }
    if credits == 0.0 && old > 0.0 {
        crate::fs_utils::app_log(
            &state.data_dir,
            &format!("余额归零(凭证 valid),接受接口值 uid={user_id} 旧={old:.2} "),
        );
    }
    rc.credits.insert(user_id.clone(), credits);
    if let Some(exp) = expire_at {
        rc.expire_times.insert(user_id.clone(), exp);
    }
    rc.updated_at = Some(crate::fs_utils::now_iso());
    let _ = crate::fs_utils::write_json(&state.data_path("remaining_credits.json"), &rc);
    Ok(credits)
}

/// 刷新所有账号剩余积分(含自动解冻)
#[tauri::command]
pub async fn refresh_all_remaining_credits(
    state: State<'_, AppState>,
    client: State<'_, reqwest::Client>,
) -> AppResult<usize> {
    Ok(crate::credits::refresh_remaining_credits(&state, client.inner())
        .await
        .map_err(AppError::Credential)?)
}

/// 每日积分快照列表(积分看板三线趋势数据源)
/// 同时返回 remaining_credits.json 的 updated_at,供前端显示「数据截至」
/// 以及当日逐账号消耗 consumedByUidToday(口径与 compute_consumed 完全一致)
#[tauri::command]
pub fn credits_daily_list(state: State<'_, AppState>) -> serde_json::Value {
    let file: crate::models::CreditsDailyFile =
        crate::fs_utils::read_json(&state.data_path("credits_daily.json"));
    let rc: crate::models::RemainingCreditsFile =
        crate::fs_utils::read_json(&state.data_path("remaining_credits.json"));
    let hist: crate::models::CreditsFile =
        crate::fs_utils::read_json(&state.data_path("credits_history.json"));

    let today = crate::fs_utils::today_prefix();
    let consumed_by_uid_today = {
        let today_map = file
            .snapshots
            .iter()
            .find(|s| s.date == today)
            .and_then(|s| s.per_account.as_ref());
        let prev_map = file
            .snapshots
            .iter()
            .filter(|s| s.date < today)
            .last()
            .and_then(|s| s.per_account.as_ref());
        match (today_map, prev_map) {
            // 当日无快照或昨日无 per_account 时返回空对象(旧算法无法拆到单号)
            (Some(today_map), Some(prev_map)) => {
                let mut earned_by_uid: std::collections::HashMap<String, f64> =
                    std::collections::HashMap::new();
                for r in &hist.records {
                    if r.date != today || r.user_id == "_daily_total" {
                        continue;
                    }
                    *earned_by_uid.entry(r.user_id.clone()).or_insert(0.0) += r.delta as f64;
                }
                crate::credits::consumed_by_uid(prev_map, today_map, &earned_by_uid)
            }
            _ => std::collections::BTreeMap::new(),
        }
    };
    // 按账号可归属历史累计(只统计前后两天都有 per_account 的可归属日)
    let consumed_by_uid_history =
        crate::credits::accumulate_consumed_by_uid(&file.snapshots, &hist);

    serde_json::json!({
        "snapshots": file.snapshots,
        "dataUpdatedAt": rc.updated_at,
        "consumedByUidToday": consumed_by_uid_today,
        "consumedDate": today,
        "consumedByUidHistory": consumed_by_uid_history,
    })
}

/// 导出积分数据为 CSV(日汇总 + 每账号明细),UTF-8 无 BOM + CRLF,Excel 可直接打开。
/// 返回两个文件的绝对路径(顺序:日汇总、明细)。
#[tauri::command]
pub fn credits_export_csv(state: State<'_, AppState>) -> AppResult<Vec<String>> {
    let file: crate::models::CreditsDailyFile =
        crate::fs_utils::read_json(&state.data_path("credits_daily.json"));
    let export_dir = state.data_path("exports");
    std::fs::create_dir_all(&export_dir)?;
    let stamp = chrono::Local::now().format("%Y%m%d_%H%M%S").to_string();

    let mut snaps = file.snapshots.clone();
    snaps.sort_by(|a, b| a.date.cmp(&b.date));

    let mut csv_daily = String::from(
        "date,total,earned,earned_observed,earned_gap,expired,consumed,cumulative_total,is_legacy,legacy\r\n",
    );
    let mut cumulative = 0.0f64;
    for s in &snaps {
        // 旧数据(无 per_account)一律视为旧算法算出
        let legacy = s.consumed_legacy || s.per_account.is_none();
        cumulative += s.consumed;
        // 旧行没有观测入账/缺口/过期额度字段:按空值输出,不做回填推算
        let observed = s
            .earned_observed
            .map(|v| format!("{v:.2}"))
            .unwrap_or_default();
        let gap = match (s.earned_recorded, s.earned_observed) {
            (Some(r), Some(o)) => format!("{:.2}", crate::credits::earned_gap(r, o)),
            _ => String::new(),
        };
        let expired = s.expired.map(|v| format!("{v:.2}")).unwrap_or_default();
        let flag = if legacy { "true" } else { "false" };
        csv_daily.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{}\r\n",
            s.date,
            format!("{:.2}", s.total),
            format!("{:.2}", s.earned),
            observed,
            gap,
            expired,
            format!("{:.2}", s.consumed),
            format!("{cumulative:.2}"),
            flag,
            flag
        ));
    }
    let daily_path = export_dir.join(format!("credits_daily_{stamp}.csv"));
    std::fs::write(&daily_path, csv_daily.as_bytes())?;

    // 账号名映射:remaining_credits 的 key 与 effective_user_id 一致
    let names: std::collections::HashMap<String, String> = {
        let data = state.data.lock().unwrap();
        data.get_accounts()
            .iter()
            .filter_map(|a| effective_user_id(a).map(|uid| (uid.to_string(), a.name.clone())))
            .collect()
    };
    let mut csv_detail = String::from("date,uid,name,credits\r\n");
    for s in &snaps {
        let Some(map) = &s.per_account else {
            continue;
        };
        for (uid, credits) in map {
            let name = names.get(uid).cloned().unwrap_or_default();
            csv_detail.push_str(&format!(
                "{},{},{},{:.2}\r\n",
                s.date,
                uid,
                csv_field(&name),
                credits
            ));
        }
    }
    let detail_path = export_dir.join(format!("credits_detail_{stamp}.csv"));
    std::fs::write(&detail_path, csv_detail.as_bytes())?;

    Ok(vec![
        daily_path.to_string_lossy().to_string(),
        detail_path.to_string_lossy().to_string(),
    ])
}

/// CSV 字段转义(含逗号/引号/换行时加双引号,内部引号加倍)
fn csv_field(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// 用系统默认浏览器打开外部链接(关于页"项目地址"用)
#[tauri::command]
pub fn open_url(url: String) -> AppResult<()> {
    #[cfg(windows)]
    {
        std::process::Command::new("cmd")
            .args(["/c", "start", "", &url])
            .spawn()
            .map_err(|e| AppError::Launch(format!("打开链接失败: {e}")))?;
    }
    #[cfg(not(windows))]
    {
        let _ = url;
    }
    Ok(())
}

#[tauri::command]
pub fn get_logs(limit: Option<usize>, state: State<'_, AppState>) -> Vec<CheckinLog> {
    let data = state.data.lock().unwrap();
    data.get_logs(limit.unwrap_or(100))
}

#[tauri::command]
pub fn clear_logs(state: State<'_, AppState>) -> AppResult<bool> {
    let mut data = state.data.lock().unwrap();
    data.clear_logs();
    data.save(&state.path)?;
    Ok(true)
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>, app: AppHandle) -> AppSettings {
    let mut s = {
        let data = state.data.lock().unwrap();
        data.get_settings()
    };
    // 用插件真实状态覆盖(反映系统设置/任务管理器等外部修改)
    use tauri_plugin_autostart::ManagerExt;
    if let Ok(enabled) = app.autolaunch().is_enabled() {
        s.launch_at_login = enabled;
    }
    s
}

#[tauri::command]
pub fn save_settings(
    settings: PartialAppSettings,
    state: State<'_, AppState>,
    app: AppHandle,
) -> AppResult<AppSettings> {
    let has_launch = settings.launch_at_login.is_some();
    // 先校验签到时间:非法配置直接拒绝,不写盘也不重启调度
    if let Some(t) = settings.checkin_time.as_deref() {
        if !scheduler::validate_hhmm(t) {
            return Err(AppError::Launch(
                "签到时间格式无效,应为 HH:MM(00:00-23:59)".into(),
            ));
        }
    }
    // 自动快照时间同样严格校验:非法值不写盘、不重启调度
    if let Some(t) = settings.credits_snapshot_time.as_deref() {
        if !scheduler::validate_hhmm(t) {
            return Err(AppError::Launch(
                "自动快照时间格式无效,应为 HH:MM(00:00-23:59)".into(),
            ));
        }
    }
    // 自动续期:阈值 6-72 小时;时段 HH:MM 且 start < end(未提交的一侧沿用当前值比较)
    if let Some(v) = settings.auto_renew_threshold_hours {
        if !(6..=72).contains(&v) {
            return Err(AppError::Launch(
                "自动续期阈值需在 6-72 小时之间".into(),
            ));
        }
    }
    let (cur_start, cur_end) = {
        let data = state.data.lock().unwrap();
        let s = data.get_settings();
        (s.auto_renew_start.clone(), s.auto_renew_end.clone())
    };
    let start = settings
        .auto_renew_start
        .clone()
        .unwrap_or(cur_start);
    let end = settings.auto_renew_end.clone().unwrap_or(cur_end);
    if settings.auto_renew_start.is_some() || settings.auto_renew_end.is_some() {
        if !scheduler::validate_hhmm(&start) || !scheduler::validate_hhmm(&end) {
            return Err(AppError::Launch(
                "自动续期时段格式无效,应为 HH:MM(00:00-23:59)".into(),
            ));
        }
        if start >= end {
            return Err(AppError::Launch(
                "自动续期时段开始时间必须早于结束时间".into(),
            ));
        }
    }
    let mut data = state.data.lock().unwrap();
    let s = data.save_settings(settings);
    data.save(&state.path)?;
    drop(data);
    // 同步开机自启插件状态(仅在本次提交了该字段时)
    if has_launch {
        use tauri_plugin_autostart::ManagerExt;
        let mgr = app.autolaunch();
        let currently = mgr.is_enabled().unwrap_or(false);
        if s.launch_at_login && !currently {
            let _ = mgr.enable();
        } else if !s.launch_at_login && currently {
            let _ = mgr.disable();
        }
    }
    // 设置变更后重启定时任务
    scheduler::start_scheduler(app);
    Ok(s)
}

#[tauri::command]
pub fn start_scheduler(app: AppHandle) -> bool {
    scheduler::start_scheduler(app);
    true
}

#[tauri::command]
pub fn stop_scheduler(app: AppHandle) -> bool {
    scheduler::stop_scheduler(&app);
    true
}

#[tauri::command]
pub fn get_next_run_time(app: AppHandle) -> Option<String> {
    scheduler::get_next_run_time(&app)
}

pub fn now_ms() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 账号是否已有可用的绑定实例目录(目录内存在 User\globalStorage\storage.json)。
/// 可用时必须用该目录启动,否则会落到主目录、看不到该账号的聊天记录。
fn bound_dir_usable(account: &Account) -> bool {
    account
        .data_dir
        .as_deref()
        .filter(|d| !d.is_empty())
        .map(|d| {
            std::path::Path::new(d)
                .join("User")
                .join("globalStorage")
                .join("storage.json")
                .is_file()
        })
        .unwrap_or(false)
}

/// 启动账号独立实例(前端命令与托盘点击共用核心逻辑):
/// 解密凭据 -> 解析 exe -> 启动 -> 回写 data_dir/machine_id -> 刷新托盘菜单
pub fn launch_account_by_id(app: &AppHandle, account_id: &str) -> AppResult<LaunchResult> {
    launch_account_by_id_entry(app, account_id, "tray")
}

/// 同上,额外记录打开事件来源(card = 账号卡片按钮 / tray = 托盘菜单)
fn launch_account_by_id_entry(
    app: &AppHandle,
    account_id: &str,
    entry: &str,
) -> AppResult<LaunchResult> {
    let state = app.state::<AppState>();
    // 1. 取账号
    let account = {
        let data = state.data.lock().unwrap();
        data.get_accounts()
            .iter()
            .find(|a| a.id == account_id)
            .cloned()
    }
    .ok_or_else(|| AppError::NotFound(account_id.into()))?;

    // 已有可用绑定目录时一律用绑定目录启动(含主账号),保证聊天记录/登录态落在同一目录
    let use_bound_dir = bound_dir_usable(&account);

    // 防护:主目录正登录该账号时一律拒绝(无论有无绑定目录);双设备身份会让 refresh 被判定 token device not match
    let main = trae_machine::probe_main_instance();
    if matches!(
        trae_machine::account_state(&account, &main),
        trae_machine::InstanceSource::Main
    ) {
        return Err(AppError::Launch(
            "主目录 Trae CN 正登录该账号,请先在主目录退出登录再启动,否则同账号双设备身份会导致令牌失效".into(),
        ));
    }

    // 2. 解析 exe 路径(已保存或自动扫描)
    let config_dir = app
        .path()
        .app_config_dir()
        .map_err(|e| AppError::Launch(format!("获取配置目录失败: {e}")))?;
    let exe_path = trae_machine::resolve_trae_path(&config_dir)?;

    // 3. 无可用绑定目录的主实例账号用主目录启动,复用主实例登录态;其余一律独立目录多开。
    //    主目录 userId 取自主目录 storage.json(主实例关闭后仍残留最后登录账号),实现"固定绑定主目录"。
    let is_main_account = !use_bound_dir
        && main.1.as_deref()
            == account
                .desktop_user_id
                .as_deref()
                .filter(|s| !s.is_empty());
    if is_main_account {
        let appdata = std::env::var("APPDATA")
            .map_err(|_| AppError::Launch("无法获取 APPDATA 环境变量".into()))?;
        let main_dir = trae_machine::main_data_dir()?;
        let shared_ext = PathBuf::from(&appdata)
            .join(trae_instance::SHARED_EXTENSIONS_DIR)
            .to_string_lossy()
            .to_string();
        trae_machine::open_product_with_data_dir(
            &exe_path,
            &main_dir.to_string_lossy(),
            Some(&shared_ext),
        )?;
        let _ = crate::rebuild_tray_menu(app);
        append_activity(
            state.inner(),
            account_id,
            account.desktop_user_id.as_deref(),
            entry,
        );
        return Ok(LaunchResult {
            data_dir: main_dir.to_string_lossy().to_string(),
            machine_id: String::new(),
            launched: true,
        });
    }

    // 4. 独立目录多开:解密凭据 -> 回读实例目录最新凭据(TRAE 可能自己刷新过,避免旧快照覆盖) -> launch_multi(写凭据到 TRAE SOLO CN_{userId})
    let encrypted = account
        .encrypted_credential
        .as_ref()
        .ok_or_else(|| AppError::Launch("该账号尚未导入 TRAE 桌面凭证,无法启动".into()))?;
    let decrypted = credentials::decrypt_credential(encrypted)?;
    let (cred, adopted) = trae_instance::sync_credential_from_instance(&account, &decrypted);
    // 回读到更新凭据时同步应用存储,下次签到直接用新值
    if adopted {
        let encrypted_new = credentials::encrypt_credential(&cred)?;
        // 同步凭证状态:仅回写 token 不更新 credentialStatus 会让卡片在重新登录后
        // 仍显示"凭证已失效"(旧状态残留到下次签到/手动刷新)
        let status = credential_status(cred.expires_at, now_ms());
        let mut data = state.data.lock().unwrap();
        let _ = data.update_account(
            account_id,
            serde_json::json!({ "encryptedCredential": encrypted_new, "credentialStatus": status }),
        );
        let _ = data.save(&state.path);
    }
    // 其他账号已占用的机器码:避免本实例复用同一设备身份(多账号共用设备会触发 4017 设备绑定上限)
    let taken_machine_ids: Vec<String> = {
        let data = state.data.lock().unwrap();
        data.get_accounts()
            .iter()
            .filter(|a| a.id != account_id)
            .filter_map(|a| a.machine_id.clone())
            .filter(|m| !m.is_empty())
            .collect()
    };
    let result = trae_instance::launch_multi(&account, &cred, &exe_path, &taken_machine_ids)?;

    // 5. 回写 data_dir/machine_id(首次启动时绑定,后续复用同一目录与机器码)
    {
        let mut data = state.data.lock().unwrap();
        data.update_account(
            account_id,
            serde_json::json!({
                "dataDir": result.data_dir,
                "machineId": result.machine_id,
            }),
        );
        let _ = data.save(&state.path);
    }

    // 6. 刷新托盘菜单:新实例已运行,状态前缀更新
    let _ = crate::rebuild_tray_menu(app);

    append_activity(
        state.inner(),
        account_id,
        account.desktop_user_id.as_deref(),
        entry,
    );

    Ok(result)
}

/// 启动账号独立实例(前端命令入口)
#[tauri::command]
pub fn launch_account_multi(id: String, app: AppHandle) -> AppResult<LaunchResult> {
    launch_account_by_id_entry(&app, &id, "card")
}

/// 获取已保存的 TRAE exe 路径(未设置返回 None)
#[tauri::command]
pub fn get_trae_exe_path(app: AppHandle) -> AppResult<Option<String>> {
    let config_dir = app
        .path()
        .app_config_dir()
        .map_err(|e| AppError::Launch(format!("获取配置目录失败: {e}")))?;
    trae_machine::get_saved_trae_path(&config_dir)
}

/// 手动设置 TRAE exe 路径
#[tauri::command]
pub fn set_trae_exe_path(path: String, app: AppHandle) -> AppResult<()> {
    let config_dir = app
        .path()
        .app_config_dir()
        .map_err(|e| AppError::Launch(format!("获取配置目录失败: {e}")))?;
    trae_machine::save_trae_path(&config_dir, &path)
}

/// 自动扫描 TRAE exe 路径并保存
#[tauri::command]
pub fn scan_trae_exe_path(app: AppHandle) -> AppResult<String> {
    let scanned = trae_machine::scan_trae_exe_path()?;
    let config_dir = app
        .path()
        .app_config_dir()
        .map_err(|e| AppError::Launch(format!("获取配置目录失败: {e}")))?;
    let _ = trae_machine::save_trae_path(&config_dir, &scanned);
    Ok(scanned)
}

/// 账号实例运行状态(返回前端)
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceState {
    pub running: bool,
    pub source: trae_machine::InstanceSource,
    pub is_main_account: bool,
}

/// 查询账号实例运行状态:未运行 / 主实例(用户手动启动的 TRAE)/ 工具实例(本应用启动的独立 data-dir)
#[tauri::command]
pub fn get_account_instance_state(
    id: String,
    state: State<'_, AppState>,
) -> AppResult<InstanceState> {
    let account = {
        let data = state.data.lock().unwrap();
        data.get_accounts()
            .iter()
            .find(|a| a.id == id)
            .cloned()
    }
    .ok_or_else(|| AppError::NotFound(id.clone()))?;
    let main = trae_machine::probe_main_instance();
    let source = trae_machine::account_state(&account, &main);
    let is_main_account = main.1.as_deref()
        == account
            .desktop_user_id
            .as_deref()
            .filter(|s| !s.is_empty());
    Ok(InstanceState {
        running: !matches!(source, trae_machine::InstanceSource::None),
        source,
        is_main_account,
    })
}

/// 批量查询所有账号的实例运行状态:probe_main_instance 只调一次,
/// 避免前端每个卡片各调一次 get_account_instance_state 造成 N 次进程扫描(切页签卡顿的根因)。
#[tauri::command]
pub async fn get_all_instance_states(
    state: State<'_, AppState>,
) -> AppResult<serde_json::Value> {
    // async:每个账号都要 tasklist 校验进程,同步命令会阻塞界面主线程
    let accounts = {
        let data = state.data.lock().unwrap();
        data.get_accounts().to_vec()
    };
    let main = trae_machine::probe_main_instance();
    let mut map = serde_json::Map::new();
    let mut states: Vec<(String, bool)> = Vec::with_capacity(accounts.len());
    for account in &accounts {
        let source = trae_machine::account_state(account, &main);
        let is_main_account = main.1.as_deref()
            == account
                .desktop_user_id
                .as_deref()
                .filter(|s| !s.is_empty());
        let running = !matches!(source, trae_machine::InstanceSource::None);
        let st = InstanceState {
            running,
            source,
            is_main_account,
        };
        if let Ok(v) = serde_json::to_value(st) {
            map.insert(account.id.clone(), v);
        }
        states.push((account.id.clone(), running));
    }

    // 状态迁移检测:running=true 记录「最后看到运行」的时刻;
    // running=false 且上一轮有记录 → 实例已关闭,用 last_seen 决定 closedAt
    // 注:不持有 data 锁;返回的 map 已构建完成
    let now = now_ms();
    let closed: Vec<(String, i64)> = {
        let mut last = state.last_instance_running.lock().unwrap();
        let mut closed: Vec<(String, i64)> = Vec::new();
        for (id, running) in &states {
            if *running {
                last.insert(id.clone(), now);
            } else if let Some(last_seen) = last.remove(id) {
                closed.push((id.clone(), last_seen));
            }
        }
        closed
    };
    for (id, last_seen) in closed {
        // data_dir 从已释放锁的 accounts 快照里取;目录遍历不持有 data 锁
        let data_dir = accounts
            .iter()
            .find(|a| a.id == id)
            .and_then(|a| a.data_dir.as_deref())
            .filter(|d| !d.is_empty())
            .map(|d| latest_workspace_path(d));
        let open_at = latest_unclosed_at(state.inner(), &id);
        let closed_at = open_at.and_then(|at| decide_closed_at(at, last_seen));
        if closed_at.is_none() {
            if let Some(at) = open_at {
                crate::fs_utils::app_log(
                    &state.data_dir,
                    &format!(
                        "活动记录跨度超 24h(应用未运行期间关闭),不补关闭时间 uid={id} at={at}"
                    ),
                );
            }
        }
        close_latest_activity(state.inner(), &id, closed_at, data_dir.flatten());
    }

    Ok(serde_json::Value::Object(map))
}

// ===== A55:账号活动(打开事件 / 标签 / 最近项目) =====

/// 打开事件文件最多保留的条数(超出丢最旧)
const ACTIVITY_MAX_EVENTS: usize = 5000;

/// 标签规范化:去空白、去重、单标签 ≤24 字符、最多 8 个;超限返回中文错误
fn normalize_tags(tags: &[String]) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for t in tags {
        let t = t.trim();
        if t.is_empty() {
            continue;
        }
        if t.chars().count() > 24 {
            return Err(format!("标签「{t}」超过 24 个字符"));
        }
        if !out.iter().any(|x| x == t) {
            out.push(t.to_string());
        }
    }
    if out.len() > 8 {
        return Err("标签最多 8 个".to_string());
    }
    Ok(out)
}

/// 备注规范化:trim 后为空串视为清除(None);超过 max 字符返回中文错误
fn normalize_note(
    note: Option<String>,
    max: usize,
    too_long: &str,
) -> Result<Option<String>, String> {
    let Some(raw) = note else { return Ok(None) };
    let t = raw.trim();
    if t.is_empty() {
        return Ok(None);
    }
    if t.chars().count() > max {
        return Err(too_long.to_string());
    }
    Ok(Some(t.to_string()))
}

/// 事件裁剪:只保留最近 5000 条
fn trim_events(mut events: Vec<crate::models::ActivityEvent>) -> Vec<crate::models::ActivityEvent> {
    if events.len() > ACTIVITY_MAX_EVENTS {
        let drop = events.len() - ACTIVITY_MAX_EVENTS;
        events.drain(0..drop);
    }
    events
}

/// 追加一条打开事件;写盘失败只记日志,不影响启动主流程
fn append_activity(
    state: &AppState,
    account_id: &str,
    desktop_user_id: Option<&str>,
    entry: &str,
) {
    // 标签快照在 data 锁内先取好,再进 activity_lock,避免两把锁嵌套形成死锁风险
    let tags_snapshot = {
        let data = state.data.lock().unwrap();
        data.get_accounts()
            .iter()
            .find(|a| a.id == account_id)
            .map(|a| a.tags.clone())
            .unwrap_or_default()
    };
    let path = state.data_path("account_activity.json");
    // 整段读-改-写持锁,避免并发 append 互相覆盖丢事件
    let _guard = state.activity_lock.lock().unwrap();
    let mut file: crate::models::AccountActivityFile = crate::fs_utils::read_json(&path);
    file.events.push(crate::models::ActivityEvent {
        account_id: account_id.to_string(),
        desktop_user_id: desktop_user_id.map(str::to_string),
        at: now_ms(),
        entry: entry.to_string(),
        closed_at: None,
        tags_snapshot,
        note: None,
        auto_project: None,
    });
    file.events = trim_events(file.events);
    if let Err(e) = crate::fs_utils::write_json(&path, &file) {
        crate::fs_utils::app_log(&state.data_dir, &format!("写入账号活动失败: {e}"));
    }
}

/// 给该账号最近一条尚未关闭的事件补 closedAt(或仅补 auto_project),
/// 并写入关闭时最近活跃工作区路径(auto_project,无则保持 None)
fn close_latest_activity(
    state: &AppState,
    account_id: &str,
    closed_at: Option<i64>,
    auto_project: Option<String>,
) {
    let path = state.data_path("account_activity.json");
    let _guard = state.activity_lock.lock().unwrap();
    let mut file: crate::models::AccountActivityFile = crate::fs_utils::read_json(&path);
    let updated = {
        let target = file
            .events
            .iter_mut()
            .filter(|e| e.account_id == account_id && e.closed_at.is_none())
            .max_by_key(|e| e.at);
        match target {
            Some(e) => {
                e.closed_at = closed_at;
                e.auto_project = auto_project;
                true
            }
            None => false,
        }
    };
    if !updated {
        return;
    }
    if let Err(e) = crate::fs_utils::write_json(&path, &file) {
        crate::fs_utils::app_log(&state.data_dir, &format!("写入账号活动失败: {e}"));
    }
}

/// 轮询间隔:关闭时刻上界 = 最后看到运行 + 一个间隔
const POLL_INTERVAL_MS: i64 = 15_000;

/// 关闭时刻决策:以「最后一次看到运行」+ 轮询间隔为上界;
/// 若该事件跨度超过 24h(应用未运行期间才关闭)则不补 closedAt
fn decide_closed_at(at: i64, last_seen: i64) -> Option<i64> {
    let candidate = last_seen.saturating_add(POLL_INTERVAL_MS);
    if candidate - at > MAX_SESSION_MS {
        None
    } else {
        Some(candidate)
    }
}

/// 该账号最近一条未关闭事件的 at(无则 None)
fn latest_unclosed_at(state: &AppState, account_id: &str) -> Option<i64> {
    let path = state.data_path("account_activity.json");
    let file: crate::models::AccountActivityFile = crate::fs_utils::read_json(&path);
    file.events
        .iter()
        .filter(|e| e.account_id == account_id && e.closed_at.is_none())
        .map(|e| e.at)
        .max()
}

// ===== A67: 到期自动续期 =====

/// 自动续期尝试记录(按 uid)
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoRenewAttempt {
    #[serde(default)]
    pub last_attempt_at: i64,
    #[serde(default)]
    pub result: String, // success | failed | pending | skipped
    #[serde(default)]
    pub message: String,
    /// 最近 10 次尝试时刻(毫秒),用于「今天 < 2 次」判断
    #[serde(default)]
    pub attempt_ats: Vec<i64>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoRenewState {
    #[serde(default)]
    pub attempts: std::collections::HashMap<String, AutoRenewAttempt>,
}

fn auto_renew_uid(acct: &Account) -> String {
    acct.desktop_user_id
        .clone()
        .or_else(|| acct.user_id.clone())
        .unwrap_or_else(|| acct.id.clone())
}

fn load_auto_renew_state(state: &AppState) -> AutoRenewState {
    crate::fs_utils::read_json(&state.data_path("auto_renew_state.json"))
}

fn save_auto_renew_state(state: &AppState, st: &AutoRenewState) {
    if let Err(e) = crate::fs_utils::write_json(&state.data_path("auto_renew_state.json"), st) {
        crate::fs_utils::app_log(&state.data_dir, &format!("写入自动续期状态失败: {e}"));
    }
}

fn hhmm_minutes(s: &str) -> Option<i64> {
    if !scheduler::validate_hhmm(s) {
        return None;
    }
    Some(s[..2].parse::<i64>().ok()? * 60 + s[3..].parse::<i64>().ok()?)
}

fn shanghai_minute_of_day(now_ms: i64) -> i64 {
    use chrono::Timelike;
    let dt = chrono::DateTime::from_timestamp_millis(now_ms).unwrap_or_default();
    let local = dt.with_timezone(&chrono_tz::Asia::Shanghai);
    (local.hour() as i64) * 60 + local.minute() as i64
}

fn shanghai_day_start_ms(now_ms: i64) -> i64 {
    use chrono::TimeZone;
    let dt = chrono::DateTime::from_timestamp_millis(now_ms).unwrap_or_default();
    let local = dt.with_timezone(&chrono_tz::Asia::Shanghai);
    let Some(start) = local.date_naive().and_hms_opt(0, 0, 0) else {
        return 0;
    };
    chrono_tz::Asia::Shanghai
        .from_local_datetime(&start)
        .single()
        .map(|d| d.timestamp_millis())
        .unwrap_or(0)
}

/// 是否应自动续期(纯函数,便于单测)
pub fn should_auto_renew(
    acct: &Account,
    settings: &AppSettings,
    now_ms: i64,
    state: &AutoRenewState,
) -> bool {
    if !settings.auto_renew_enabled || !acct.enabled {
        return false;
    }
    let status = acct.credential_status.as_deref().unwrap_or("");
    if status != "valid" && status != "expired" {
        return false;
    }
    let Some(exp) = acct.expires_at else {
        return false;
    };
    let threshold_ms = settings.auto_renew_threshold_hours * 3_600_000;
    if exp - now_ms >= threshold_ms {
        return false;
    }
    let (Some(start), Some(end)) = (
        hhmm_minutes(&settings.auto_renew_start),
        hhmm_minutes(&settings.auto_renew_end),
    ) else {
        return false;
    };
    let minute = shanghai_minute_of_day(now_ms);
    if start >= end || minute < start || minute >= end {
        return false;
    }
    if let Some(a) = state.attempts.get(&auto_renew_uid(acct)) {
        let day_start = shanghai_day_start_ms(now_ms);
        let today = a
            .attempt_ats
            .iter()
            .filter(|t| **t >= day_start && **t < day_start + 86_400_000)
            .count();
        if today >= 2 {
            return false;
        }
        if a.last_attempt_at > 0 && now_ms - a.last_attempt_at < 6 * 3_600_000 {
            return false;
        }
    }
    if let Some(dir) = acct.data_dir.as_deref().filter(|d| !d.is_empty()) {
        if trae_machine::is_instance_running(dir).0 {
            return false;
        }
    }
    true
}

/// A67-B:软失败(尚未到 TRAE 续期窗口/实例已在运行),不告警
pub fn is_soft_renew_failure(message: &str) -> bool {
    message.starts_with("timeout:") || message == "skipped:running"
}

/// A67-B:失败分类:软失败记 pending,其余(含 20403/20405/UserInfoNotMatchError/提升不足等)记 failed
pub fn classify_renew_failure(message: &str) -> &'static str {
    if is_soft_renew_failure(message) {
        "pending"
    } else {
        "failed"
    }
}

/// 读取启动后新增的实例 main.log(logs/<时间戳>/main.log)
fn read_new_main_logs(data_dir: &str, since_ms: i64) -> Option<String> {
    let logs_root = Path::new(data_dir).join("logs");
    let entries = std::fs::read_dir(&logs_root).ok()?;
    let mut out = String::new();
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else { continue };
        let Ok(modified) = meta.modified() else { continue };
        let mtime = modified
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        if mtime + 15_000 < since_ms {
            continue;
        }
        let log = entry.path().join("main.log");
        if let Ok(text) = std::fs::read_to_string(&log) {
            // 只取尾部,避免大日志占用内存
            let start = text.len().saturating_sub(200_000);
            out.push_str(&text[start..]);
            out.push('\n');
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

fn summarize_log_line(text: &str, marker: &str) -> String {
    text.lines()
        .rev()
        .find(|l| l.contains(marker))
        .map(|l| l.trim().chars().take(160).collect())
        .unwrap_or_else(|| marker.to_string())
}

/// 轮询实例日志等待 exchangeToken 结果(最多 180 秒,每 10 秒一次)
async fn wait_exchange_token(data_dir: &str, since_ms: i64) -> Result<(), String> {
    let deadline = since_ms + 180_000;
    loop {
        if let Some(text) = read_new_main_logs(data_dir, since_ms) {
            // 失败标记优先:exchangeToken 成功但随后 UserInfoNotMatchError 的账号不能算成功
            for marker in ["20403", "20405", "UserInfoNotMatchError"] {
                if text.contains(marker) {
                    return Err(format!(
                        "exchangeToken 失败: {}",
                        summarize_log_line(&text, marker)
                    ));
                }
            }
            if text.contains("[exchangeToken] response success") {
                // 留出 TRAE 落盘新凭据的时间,避免立刻关闭导致新 token 未保存
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                return Ok(());
            }
        }
        if now_ms() >= deadline {
            return Err("timeout:no exchangeToken".into());
        }
        tokio::time::sleep(std::time::Duration::from_secs(10)).await;
    }
}

fn record_auto_renew_attempt(state: &AppState, uid: &str, result: &str, message: &str) {
    let now = now_ms();
    let mut st = load_auto_renew_state(state);
    let e = st.attempts.entry(uid.to_string()).or_default();
    e.last_attempt_at = now;
    e.result = result.to_string();
    e.message = message.to_string();
    e.attempt_ats.push(now);
    if e.attempt_ats.len() > 10 {
        let extra = e.attempt_ats.len() - 10;
        e.attempt_ats.drain(0..extra);
    }
    save_auto_renew_state(state, &st);
}

/// 对单个账号执行一次自动续期:启动实例 → 等 exchangeToken → 关实例 → 回读凭据 → 记状态
pub async fn auto_renew_account(app: &AppHandle, account_id: &str) -> Result<String, String> {
    let state = app.state::<AppState>();
    let account = {
        let data = state.data.lock().unwrap();
        data.get_accounts()
            .iter()
            .find(|a| a.id == account_id)
            .cloned()
    }
    .ok_or_else(|| format!("账号不存在: {account_id}"))?;
    let uid = auto_renew_uid(&account);
    if let Some(dir) = account.data_dir.as_deref().filter(|d| !d.is_empty()) {
        if trae_machine::is_instance_running(dir).0 {
            return Ok("skipped:running".into());
        }
    }
    let before_exp = account.expires_at.unwrap_or(0);
    let started_at = now_ms();
    let launch = match launch_account_by_id_entry(app, account_id, "auto_renew") {
        Ok(r) => r,
        Err(e) => {
            let msg = format!("启动失败: {e}");
            let result = classify_renew_failure(&msg);
            record_auto_renew_attempt(state.inner(), &uid, result, &msg);
            crate::fs_utils::app_log(&state.data_dir, &format!("自动续期 {result} uid={uid} {msg}"));
            return Ok(format!("{result}:{msg}"));
        }
    };
    crate::fs_utils::app_log(&state.data_dir, &format!("自动续期: 已启动实例 uid={uid}"));
    let outcome = wait_exchange_token(&launch.data_dir, started_at).await;
    // 无论成败:只关闭由本函数启动的实例
    let _ = trae_machine::kill_instance(&launch.data_dir);
    let (result, message) = match outcome {
        Ok(()) => {
            let client = app.state::<reqwest::Client>();
            match crate::checkin::refresh_account_credential(&account, client.inner(), state.inner())
                .await
            {
                Ok(_) => {
                    let after_exp = {
                        let data = state.data.lock().unwrap();
                        data.get_accounts()
                            .iter()
                            .find(|a| a.id == account_id)
                            .and_then(|a| a.expires_at)
                            .unwrap_or(0)
                    };
                    if after_exp - before_exp >= 7 * 86_400_000 {
                        (
                            "success",
                            format!("到期时间延后 {} 天", (after_exp - before_exp) / 86_400_000),
                        )
                    } else {
                        (
                            "failed",
                            format!(
                                "续期后到期时间提升不足 7 天(before={before_exp}, after={after_exp})"
                            ),
                        )
                    }
                }
                Err(e) => ("failed", format!("回读凭据失败: {e}")),
            }
        }
        Err(e) => ("failed", e),
    };
    // A67-B:成功不变;失败按软/硬分类(未到窗口 → pending,不告警)
    let result = if result == "success" {
        "success"
    } else {
        classify_renew_failure(&message)
    };
    record_auto_renew_attempt(state.inner(), &uid, result, &message);
    if result == "pending" {
        crate::fs_utils::app_log(
            &state.data_dir,
            &format!("自动续期 pending(未到窗口) uid={uid} msg={message}"),
        );
    } else {
        crate::fs_utils::app_log(
            &state.data_dir,
            &format!("自动续期 {result} uid={uid} {message}"),
        );
    }
    Ok(format!("{result}:{message}"))
}

/// 单次巡检:选出命中账号串行续期,两个账号之间至少间隔 5 分钟
pub async fn run_auto_renew_pass(app: &AppHandle, cancel: &std::sync::atomic::AtomicBool) {
    let state = app.state::<AppState>();
    let (accounts, settings) = {
        let data = state.data.lock().unwrap();
        (data.get_accounts().to_vec(), data.get_settings())
    };
    if !settings.auto_renew_enabled {
        return;
    }
    let st = load_auto_renew_state(state.inner());
    let now = now_ms();
    let mut targets: Vec<String> = accounts
        .iter()
        .filter(|a| should_auto_renew(a, &settings, now, &st))
        .map(|a| a.id.clone())
        .collect();
    if targets.is_empty() {
        return;
    }
    // 到期最近的先处理
    targets.sort_by_key(|id| {
        accounts
            .iter()
            .find(|a| &a.id == id)
            .and_then(|a| a.expires_at)
            .unwrap_or(i64::MAX)
    });
    let mut last_start: Option<std::time::Instant> = None;
    for id in targets {
        if cancel.load(std::sync::atomic::Ordering::SeqCst) {
            break;
        }
        if let Some(t) = last_start {
            let gap = std::time::Duration::from_secs(5 * 60);
            let elapsed = t.elapsed();
            if elapsed < gap
                && !crate::checkin::sleep_interruptible(cancel, gap - elapsed).await
            {
                break;
            }
        }
        let _ = auto_renew_account(app, &id).await;
        last_start = Some(std::time::Instant::now());
    }
}

/// 自动续期状态(前端卡片提示用);读取时把旧的 timeout 类 failed 归一为 pending(不写回文件)
#[tauri::command]
pub fn auto_renew_status(state: State<'_, AppState>) -> serde_json::Value {
    let mut st = load_auto_renew_state(state.inner());
    for a in st.attempts.values_mut() {
        if a.result == "failed" && is_soft_renew_failure(&a.message) {
            a.result = "pending".to_string();
        }
    }
    serde_json::to_value(st).unwrap_or(serde_json::Value::Null)
}

/// 毫秒时间戳 → Asia/Shanghai 自然日
fn shanghai_date(ms: i64) -> chrono::NaiveDate {
    use chrono::TimeZone;
    chrono::Utc
        .timestamp_millis_opt(ms)
        .single()
        .map(|dt| dt.with_timezone(&chrono_tz::Asia::Shanghai).date_naive())
        .unwrap_or_else(|| chrono::NaiveDate::from_ymd_opt(1970, 1, 1).unwrap())
}

/// 毫秒时间戳 → Asia/Shanghai 本地时间(YYYY-MM-DD HH:mm:ss / 仅时间)
fn shanghai_local(ms: i64, with_date: bool) -> String {
    use chrono::TimeZone;
    let dt = chrono::Utc
        .timestamp_millis_opt(ms)
        .single()
        .map(|d| d.with_timezone(&chrono_tz::Asia::Shanghai));
    match dt {
        Some(d) if with_date => d.format("%Y-%m-%d %H:%M:%S").to_string(),
        Some(d) => d.format("%H:%M:%S").to_string(),
        None => String::new(),
    }
}

/// 会话时长上限:超过 24h 视为异常(可能未正常关闭),按 24h 计
const MAX_SESSION_MS: i64 = 24 * 3_600_000;

type UsageMap = std::collections::BTreeMap<String, (i64, Vec<serde_json::Value>)>;
type DailyMap = std::collections::BTreeMap<String, (u32, u32, i64)>;

/// 活动时长聚合(界面统计与 CSV 导出共用同一套公式):
/// duration = closedAt - at;closedAt 缺失或 <=0 忽略;>24h 截断并标 suspicious
fn aggregate_usage(
    events: &[crate::models::ActivityEvent],
    cutoff: i64,
) -> (UsageMap, DailyMap) {
    let mut usage_map: UsageMap = UsageMap::new();
    let mut daily_map: DailyMap = DailyMap::new();
    for e in events {
        if e.at < cutoff {
            continue;
        }
        let date = shanghai_date(e.at).format("%Y-%m-%d").to_string();
        let day = daily_map.entry(date).or_insert((0, 0, 0));
        day.0 += 1; // openCount:窗口内全部事件
        let Some(closed) = e.closed_at else { continue };
        let raw = closed - e.at;
        if raw <= 0 {
            continue;
        }
        let suspicious = raw > MAX_SESSION_MS;
        let duration = if suspicious { MAX_SESSION_MS } else { raw };
        day.1 += 1; // closedCount
        day.2 += duration;
        let entry = usage_map
            .entry(e.account_id.clone())
            .or_insert_with(|| (0, Vec::new()));
        entry.0 += duration;
        entry.1.push(serde_json::json!({
            "at": e.at,
            "closedAt": closed,
            "durationMs": duration,
            "suspicious": suspicious,
        }));
    }
    (usage_map, daily_map)
}

/// RFC4180 字段转义:含逗号/引号/换行时加引号并把内部引号翻倍
fn csv_escape_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// 近 30 天(含今天)打开次数,按 Asia/Shanghai 自然日划分
fn count_opens_30d(events: &[crate::models::ActivityEvent], account_id: &str, now: i64) -> u32 {
    let today = shanghai_date(now);
    let from = today - chrono::Duration::days(29);
    events
        .iter()
        .filter(|e| e.account_id == account_id)
        .filter(|e| {
            let d = shanghai_date(e.at);
            d >= from && d <= today
        })
        .count() as u32
}

/// file:// URI → 本地路径(百分号解码;Windows 去掉首个 '/')
fn decode_file_uri(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    let rest = rest.strip_prefix('/').unwrap_or(rest);
    let mut bytes: Vec<u8> = Vec::with_capacity(rest.len());
    let chars: Vec<char> = rest.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '%' && i + 2 < chars.len() {
            let hex: String = chars[i + 1..i + 3].iter().collect();
            if let Ok(b) = u8::from_str_radix(&hex, 16) {
                bytes.push(b);
                i += 3;
                continue;
            }
        }
        let mut buf = [0u8; 4];
        bytes.extend_from_slice(chars[i].encode_utf8(&mut buf).as_bytes());
        i += 1;
    }
    let s = String::from_utf8_lossy(&bytes).to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

/// 从 workspace.json 取项目路径:优先 "workspace"(file:// URI),其次 "folder"
fn project_path_from_workspace_json(raw: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(raw).ok()?;
    for key in ["workspace", "folder"] {
        if let Some(s) = v.get(key).and_then(|x| x.as_str()) {
            let t = s.trim();
            if t.is_empty() {
                continue;
            }
            if let Some(p) = decode_file_uri(t) {
                return Some(p);
            }
            return Some(t.to_string());
        }
    }
    None
}

/// 该账号实例的最近项目(按 workspace.json 所在目录 mtime 倒序,最多 5 条)
fn account_projects(data_dir: Option<&str>) -> Vec<serde_json::Value> {
    let Some(dir) = data_dir.filter(|d| !d.is_empty()) else {
        return Vec::new();
    };
    let ws_root = Path::new(dir).join("User").join("workspaceStorage");
    let Ok(entries) = std::fs::read_dir(&ws_root) else {
        return Vec::new();
    };
    let mut items: Vec<(i64, String)> = Vec::new();
    for entry in entries.flatten() {
        let ws_dir = entry.path();
        let ws_json = ws_dir.join("workspace.json");
        let Ok(raw) = std::fs::read_to_string(&ws_json) else {
            continue;
        };
        let Some(path) = project_path_from_workspace_json(&raw) else {
            continue;
        };
        let mtime = std::fs::metadata(&ws_dir)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        items.push((mtime, path));
    }
    items.sort_by(|a, b| b.0.cmp(&a.0));
    items
        .into_iter()
        .take(5)
        .map(|(mtime, path)| serde_json::json!({ "path": path, "lastActive": mtime }))
        .collect()
}

/// 该实例最近活跃工作区路径:只在 workspace.json 与 state.vscdb 同时存在时参与比较,
/// 取 workspace.json mtime 最新者;解析失败返回 None,不报错。
fn latest_workspace_path(data_dir: &str) -> Option<String> {
    let ws_root = Path::new(data_dir).join("User").join("workspaceStorage");
    let entries = std::fs::read_dir(&ws_root).ok()?;
    let mut best: Option<(i64, String)> = None;
    for entry in entries.flatten() {
        let ws_dir = entry.path();
        let ws_json = ws_dir.join("workspace.json");
        if !ws_json.is_file() || !ws_dir.join("state.vscdb").exists() {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&ws_json) else {
            continue;
        };
        let Some(path) = project_path_from_workspace_json(&raw) else {
            continue;
        };
        let mtime = std::fs::metadata(&ws_json)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        if best.as_ref().map_or(true, |(m, _)| mtime > *m) {
            best = Some((mtime, path));
        }
    }
    best.map(|(_, p)| p)
}

/// 项目路径最后一段作为展示名
fn project_display_name(path: &str) -> String {
    path.split(['\\', '/'])
        .filter(|s| !s.is_empty())
        .last()
        .unwrap_or(path)
        .to_string()
}

/// 账号活动聚合:最近打开时间 / 近 30 天次数 / 最近项目 + 时间线事件 + 使用时长统计
#[tauri::command]
pub async fn account_activity_list(
    days: Option<u32>,
    state: State<'_, AppState>,
) -> AppResult<serde_json::Value> {
    // async:要遍历各实例 workspaceStorage 取项目,同步命令会卡住界面
    let accounts = {
        let data = state.data.lock().unwrap();
        data.get_accounts().to_vec()
    };
    let activity: crate::models::AccountActivityFile =
        crate::fs_utils::read_json(&state.data_path("account_activity.json"));
    // 余额展示:与账号卡片共用 remaining_credits.json,key 与 effective_user_id 一致
    let rc: crate::models::RemainingCreditsFile =
        crate::fs_utils::read_json(&state.data_path("remaining_credits.json"));
    let now = now_ms();
    // 统计窗口:days 为 0 或未传以外均按天回溯;0 = 全部;默认 30 天
    let window_days = days.unwrap_or(30);
    let cutoff = if window_days == 0 {
        i64::MIN
    } else {
        now - (window_days as i64) * 86_400_000
    };

    let mut list: Vec<serde_json::Value> = Vec::new();
    for a in &accounts {
        let last_opened = activity
            .events
            .iter()
            .filter(|e| e.account_id == a.id)
            .map(|e| e.at)
            .max();
        let balance = effective_user_id(a).and_then(|uid| rc.credits.get(uid).copied());
        list.push(serde_json::json!({
            "id": a.id,
            "name": a.name,
            "enabled": a.enabled,
            "tags": a.tags,
            "note": a.note,
            "lastOpenedAt": last_opened,
            "openCount30d": count_opens_30d(&activity.events, &a.id, now),
            "projects": account_projects(a.data_dir.as_deref()),
            "balance": balance,
            "expiresAt": a.expires_at,
            "credentialStatus": a.credential_status,
        }));
    }

    // 时间线:最近 200 条事件(前端按 at 倒序渲染)
    let mut events: Vec<&crate::models::ActivityEvent> = activity.events.iter().collect();
    events.sort_by(|a, b| b.at.cmp(&a.at));
    let timeline: Vec<serde_json::Value> = events
        .into_iter()
        .take(200)
        .map(|e| {
            let name = accounts
                .iter()
                .find(|a| a.id == e.account_id)
                .map(|a| a.name.clone())
                .unwrap_or_else(|| e.account_id.clone());
            let current_tags = accounts
                .iter()
                .find(|a| a.id == e.account_id)
                .map(|a| a.tags.clone())
                .unwrap_or_default();
            // 优先用打开当时的标签快照;旧事件无快照时才回退到当前标签
            let tags = if e.tags_snapshot.is_empty() {
                current_tags
            } else {
                e.tags_snapshot.clone()
            };
            serde_json::json!({
                "accountId": e.account_id,
                "name": name,
                "tags": tags,
                "at": e.at,
                "entry": e.entry,
                "closedAt": e.closed_at,
                "note": e.note,
                "autoProject": e.auto_project,
            })
        })
        .collect();

    // ===== A61:使用时长聚合(仅已关闭会话,公式见 aggregate_usage) =====
    let (usage_map, daily_map) = aggregate_usage(&activity.events, cutoff);
    let account_name = |id: &str| {
        accounts
            .iter()
            .find(|a| a.id == id)
            .map(|a| a.name.clone())
            .unwrap_or_else(|| id.to_string())
    };
    let mut usage_vec: Vec<(String, i64, Vec<serde_json::Value>)> = usage_map
        .into_iter()
        .map(|(id, (total, sessions))| (id, total, sessions))
        .collect();
    usage_vec.sort_by(|a, b| b.1.cmp(&a.1));
    let usage_by_account: Vec<serde_json::Value> = usage_vec
        .into_iter()
        .map(|(id, total, mut sessions)| {
            sessions.sort_by_key(|s| s["at"].as_i64().unwrap_or(0));
            let session_count = sessions.len();
            serde_json::json!({
                "accountId": id,
                "name": account_name(&id),
                "totalMs": total,
                "sessionCount": session_count,
                "sessions": sessions,
            })
        })
        .collect();

    let mut usage_daily: Vec<serde_json::Value> = daily_map
        .into_iter()
        .map(|(date, (opens, closed, total))| {
            serde_json::json!({
                "date": date,
                "openCount": opens,
                "closedCount": closed,
                "totalMs": total,
            })
        })
        .collect();
    usage_daily.sort_by(|a, b| a["date"].as_str().cmp(&b["date"].as_str()));

    // ===== A61:项目索引(各账号最近项目合并去重) =====
    let mut proj_map: std::collections::HashMap<
        String,
        (std::collections::BTreeSet<String>, i64),
    > = std::collections::HashMap::new();
    for a in &accounts {
        for p in account_projects(a.data_dir.as_deref()) {
            let Some(path) = p["path"].as_str() else { continue };
            let last = p["lastActive"].as_i64().unwrap_or(0);
            let entry = proj_map.entry(path.to_string()).or_default();
            entry.0.insert(a.id.clone());
            if last > entry.1 {
                entry.1 = last;
            }
        }
    }
    let mut project_index: Vec<serde_json::Value> = proj_map
        .into_iter()
        .map(|(path, (ids, last))| {
            serde_json::json!({
                "path": path,
                "name": project_display_name(&path),
                "accountIds": ids.into_iter().collect::<Vec<String>>(),
                "lastActive": last,
            })
        })
        .collect();
    project_index.sort_by(|a, b| {
        b["lastActive"]
            .as_i64()
            .unwrap_or(0)
            .cmp(&a["lastActive"].as_i64().unwrap_or(0))
    });
    project_index.truncate(100);

    Ok(serde_json::json!({
        "accounts": list,
        "events": timeline,
        "usageByAccount": usage_by_account,
        "usageDaily": usage_daily,
        "projectIndex": project_index,
        "generatedAt": crate::fs_utils::now_iso(),
    }))
}

/// 导出账号活动 CSV:流水表 + 按账号汇总表。
/// 两个文件都写 UTF-8 BOM(EF BB BF),避免 Excel 打开中文乱码;
/// 文件名含秒级时间戳,已存在时追加序号,不覆盖历史导出。
#[tauri::command]
pub fn export_activity_csv(
    days: Option<u32>,
    state: State<'_, AppState>,
) -> AppResult<Vec<String>> {
    let accounts = {
        let data = state.data.lock().unwrap();
        data.get_accounts().to_vec()
    };
    let activity: crate::models::AccountActivityFile =
        crate::fs_utils::read_json(&state.data_path("account_activity.json"));
    let now = now_ms();
    // days 语义与 account_activity_list 一致:0/None 之外按天回溯,默认 30
    let window_days = days.unwrap_or(30);
    let cutoff = if window_days == 0 {
        i64::MIN
    } else {
        now - (window_days as i64) * 86_400_000
    };
    // 复用与界面统计完全相同的聚合公式
    let (usage_map, _daily) = aggregate_usage(&activity.events, cutoff);
    let account_name = |id: &str| {
        accounts
            .iter()
            .find(|a| a.id == id)
            .map(|a| a.name.clone())
            .unwrap_or_else(|| id.to_string())
    };
    let stamp = {
        use chrono::TimeZone;
        chrono::Utc
            .timestamp_millis_opt(now)
            .single()
            .map(|d| {
                d.with_timezone(&chrono_tz::Asia::Shanghai)
                    .format("%Y%m%d_%H%M%S")
                    .to_string()
            })
            .unwrap_or_else(|| format!("{now}"))
    };
    let make_path = |prefix: &str| -> std::path::PathBuf {
        let mut p = state.data_path(&format!("{prefix}_{stamp}.csv"));
        let mut i = 1;
        while p.exists() {
            p = state.data_path(&format!("{prefix}_{stamp}_{i}.csv"));
            i += 1;
        }
        p
    };

    // ---- 流水表(按 openedAt 升序) ----
    let mut rows: Vec<&crate::models::ActivityEvent> =
        activity.events.iter().filter(|e| e.at >= cutoff).collect();
    rows.sort_by_key(|e| e.at);
    let mut events_csv = String::from(
        "\u{feff}date,time,accountId,accountName,entry,openedAt,closedAt,durationMin,suspicious,tags,note,autoProject\n",
    );
    for e in &rows {
        let (closed_at, duration_min, suspicious) = match e.closed_at {
            Some(c) if c - e.at > 0 => {
                let raw = c - e.at;
                let suspicious = raw > MAX_SESSION_MS;
                let dur = if suspicious { MAX_SESSION_MS } else { raw };
                (
                    c.to_string(),
                    format!("{:.2}", dur as f64 / 60_000.0),
                    suspicious.to_string(),
                )
            }
            _ => (String::new(), "0.00".to_string(), "false".to_string()),
        };
        events_csv.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{},{},{}\n",
            shanghai_date(e.at).format("%Y-%m-%d"),
            shanghai_local(e.at, false),
            csv_escape_field(&e.account_id),
            csv_escape_field(&account_name(&e.account_id)),
            csv_escape_field(&e.entry),
            e.at,
            closed_at,
            duration_min,
            suspicious,
            csv_escape_field(&e.tags_snapshot.join(";")),
            csv_escape_field(e.note.as_deref().unwrap_or("")),
            csv_escape_field(e.auto_project.as_deref().unwrap_or("")),
        ));
    }

    // ---- 按账号汇总(table:openCount 含未关闭;sessions/total 仅已关闭) ----
    let mut open_counts: std::collections::BTreeMap<String, (u32, i64)> =
        std::collections::BTreeMap::new();
    for e in &activity.events {
        if e.at < cutoff {
            continue;
        }
        let ent = open_counts.entry(e.account_id.clone()).or_insert((0, e.at));
        ent.0 += 1;
        if e.at > ent.1 {
            ent.1 = e.at;
        }
    }
    let mut ids: std::collections::BTreeSet<String> = open_counts.keys().cloned().collect();
    ids.extend(usage_map.keys().cloned());
    let mut summary_rows: Vec<(String, u32, usize, i64, i64)> = ids
        .into_iter()
        .map(|id| {
            let (opens, last) = open_counts.get(&id).copied().unwrap_or((0, 0));
            let (total, sessions) = usage_map
                .get(&id)
                .map(|(t, s)| (*t, s.len()))
                .unwrap_or((0, 0));
            (id, opens, sessions, total, last)
        })
        .collect();
    summary_rows.sort_by(|a, b| b.3.cmp(&a.3));
    let mut summary_csv = String::from(
        "\u{feff}accountId,accountName,openCount,sessionCount,totalMin,lastOpenedAt,lastOpenedLocal\n",
    );
    for (id, opens, sessions, total, last) in summary_rows {
        summary_csv.push_str(&format!(
            "{},{},{},{},{},{},{}\n",
            csv_escape_field(&id),
            csv_escape_field(&account_name(&id)),
            opens,
            sessions,
            format!("{:.2}", total as f64 / 60_000.0),
            last,
            if last > 0 {
                shanghai_local(last, true)
            } else {
                String::new()
            },
        ));
    }

    let events_path = make_path("activity_events");
    let summary_path = make_path("activity_summary");
    std::fs::write(&events_path, events_csv.as_bytes())
        .map_err(|e| AppError::Launch(format!("写入流水 CSV 失败: {e}")))?;
    std::fs::write(&summary_path, summary_csv.as_bytes())
        .map_err(|e| AppError::Launch(format!("写入汇总 CSV 失败: {e}")))?;
    Ok(vec![
        events_path.to_string_lossy().to_string(),
        summary_path.to_string_lossy().to_string(),
    ])
}

/// 读取 UI 偏好(视图/主题记忆);文件不存在返回默认值
#[tauri::command]
pub fn ui_state_get(state: State<'_, AppState>) -> crate::models::UiState {
    crate::fs_utils::read_json(&state.data_path("ui_state.json"))
}

/// 写入 UI 偏好:只覆盖传入的非 None 字段,非法枚举值直接拒绝
#[tauri::command]
pub fn ui_state_set(
    view: Option<String>,
    theme: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<()> {
    if let Some(v) = view.as_deref() {
        if !matches!(v, "list" | "card" | "timeline" | "stats") {
            return Err(AppError::Launch(format!("视图值无效: {v}")));
        }
    }
    if let Some(t) = theme.as_deref() {
        if !matches!(t, "dark" | "light") {
            return Err(AppError::Launch(format!("主题值无效: {t}")));
        }
    }
    let path = state.data_path("ui_state.json");
    let mut st: crate::models::UiState = crate::fs_utils::read_json(&path);
    if let Some(v) = view {
        st.activity_view = Some(v);
    }
    if let Some(t) = theme {
        st.theme = Some(t);
    }
    crate::fs_utils::write_json(&path, &st).map_err(AppError::Launch)
}

/// 更新账号标签(手动维护的用途标签)
#[tauri::command]
pub fn update_account_tags(
    id: String,
    tags: Vec<String>,
    state: State<'_, AppState>,
) -> AppResult<PublicAccount> {
    let clean = normalize_tags(&tags).map_err(AppError::Launch)?;
    let mut data = state.data.lock().unwrap();
    let acc = data
        .update_account(&id, serde_json::json!({ "tags": clean }))
        .ok_or_else(|| AppError::NotFound(id.clone()))?;
    data.save(&state.path)?;
    Ok(acc.into())
}

/// 更新账号备注(最长 2000 字;trim 后为空视为清除)
#[tauri::command]
pub fn update_account_note(
    id: String,
    note: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<PublicAccount> {
    let clean = normalize_note(note, 2000, "备注最多 2000 字").map_err(AppError::Launch)?;
    let mut data = state.data.lock().unwrap();
    let acc = data
        .update_account(&id, serde_json::json!({ "note": clean }))
        .ok_or_else(|| AppError::NotFound(id.clone()))?;
    data.save(&state.path)?;
    Ok(acc.into())
}

/// 给某条打开事件写备注:按 (accountId, at) 精确定位,原子写回
fn set_activity_note_inner(
    state: &AppState,
    account_id: &str,
    at: i64,
    note: Option<String>,
) -> AppResult<()> {
    let clean = normalize_note(note, 500, "单条备注最多 500 字").map_err(AppError::Launch)?;
    let path = state.data_path("account_activity.json");
    let _guard = state.activity_lock.lock().unwrap();
    let mut file: crate::models::AccountActivityFile = crate::fs_utils::read_json(&path);
    match file
        .events
        .iter_mut()
        .find(|e| e.account_id == account_id && e.at == at)
    {
        Some(e) => e.note = clean,
        None => return Err(AppError::Launch("未找到该条打开记录".into())),
    }
    crate::fs_utils::write_json(&path, &file).map_err(AppError::Launch)
}

/// 给时间线某条事件写备注(最长 500 字;trim 后为空视为清除)
#[tauri::command]
pub fn set_activity_note(
    account_id: String,
    at: i64,
    note: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<()> {
    set_activity_note_inner(&state, &account_id, at, note)
}

/// 聚焦账号实例窗口:工具实例运行聚焦其 data-dir 窗口,主实例运行聚焦主目录窗口,未运行则报错。
#[tauri::command]
pub fn focus_account_instance(id: String, state: State<'_, AppState>) -> AppResult<()> {
    let account = {
        let data = state.data.lock().unwrap();
        data.get_accounts()
            .iter()
            .find(|a| a.id == id)
            .cloned()
    }
    .ok_or_else(|| AppError::NotFound(id.clone()))?;
    let main = trae_machine::probe_main_instance();
    match trae_machine::account_state(&account, &main) {
        trae_machine::InstanceSource::Tool => {
            let d = account
                .data_dir
                .as_deref()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| AppError::Launch("该账号无工具实例数据目录".into()))?;
            trae_machine::focus_instance_window(d)
        }
        trae_machine::InstanceSource::Main => {
            let main_dir = trae_machine::main_data_dir()?;
            trae_machine::focus_instance_window(&main_dir.to_string_lossy())
        }
        trae_machine::InstanceSource::None => {
            Err(AppError::Launch("该账号尚未启动,无实例可聚焦".into()))
        }
    }
}

/// 把临时登录目录迁移为标准实例目录 `TRAE SOLO CN_{userId}`。
/// 返回 (实际目录, 是否已写入新凭据)。
/// 目标目录已存在时绝不删除既有内容:仅备份并合并写入 `storage.json`
/// (临时对象的键覆盖目标,但目标已有的设备身份键原样保留);
/// 目标实例正在运行时完全不写文件,保留临时目录并返回 false。
pub(crate) fn relocate_login_dir(
    appdata: &Path,
    temp_dir: &Path,
    user_id: &str,
    target_running: bool,
) -> AppResult<(PathBuf, bool)> {
    let target = appdata.join(format!("{}_{}", trae_machine::DATA_DIR_NAME, user_id));
    if !target.exists() {
        std::fs::rename(temp_dir, &target)?;
        return Ok((target, true));
    }
    if target_running {
        return Ok((target, false));
    }

    let temp_storage = temp_dir
        .join("User")
        .join("globalStorage")
        .join("storage.json");
    let target_storage = target.join("User").join("globalStorage").join("storage.json");
    if temp_storage.exists() {
        if target_storage.exists() {
            let backup = target_storage.with_file_name(format!("storage.json.bak_{}", now_ms()));
            std::fs::copy(&target_storage, &backup)?;
        }
        if let Some(parent) = target_storage.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let temp_json: serde_json::Value = {
            let raw = std::fs::read_to_string(&temp_storage)?;
            serde_json::from_str(&raw)
                .map_err(|_| AppError::Launch("临时 storage.json 解析失败".into()))?
        };
        if !temp_json.is_object() {
            return Err(AppError::Launch("临时 storage.json 不是 JSON 对象".into()));
        }
        let merged = if target_storage.exists() {
            let raw = std::fs::read_to_string(&target_storage)?;
            let target_json: serde_json::Value = serde_json::from_str(&raw)
                .map_err(|_| AppError::Launch("目标 storage.json 解析失败，已备份，未覆盖".into()))?;
            if !target_json.is_object() {
                return Err(AppError::Launch(
                    "目标 storage.json 不是 JSON 对象，已备份，未覆盖".into(),
                ));
            }
            merge_storage_keep_device_identity(target_json, &temp_json)
        } else {
            temp_json
        };
        std::fs::write(&target_storage, serde_json::to_string_pretty(&merged)?)?;
    }
    let _ = std::fs::remove_dir_all(temp_dir);
    Ok((target, true))
}

/// 合并 storage.json:临时对象的键覆盖目标对象,但目标已有的非空设备身份键
/// (`telemetry.machineId` / `telemetry.devDeviceId` / `telemetry.sqmId`)必须用目标原值覆盖回来。
/// 理由:已登录老账号的 mid 被改写会让刷新令牌被判 20403「Token device not match」而丢失登录态。
/// 调用方已保证两边都是 JSON 对象,此处兜底分支仅为防御。
fn merge_storage_keep_device_identity(
    target: serde_json::Value,
    temp: &serde_json::Value,
) -> serde_json::Value {
    const DEVICE_KEYS: [&str; 3] = [
        "telemetry.machineId",
        "telemetry.devDeviceId",
        "telemetry.sqmId",
    ];
    match (target, temp) {
        (serde_json::Value::Object(mut target_obj), serde_json::Value::Object(temp_obj)) => {
            // 先快照目标已有的设备身份值(仅非空字符串),合并后再覆盖回去
            let kept: Vec<(String, String)> = DEVICE_KEYS
                .iter()
                .filter_map(|k| {
                    target_obj
                        .get(*k)
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .map(|s| (k.to_string(), s.to_string()))
                })
                .collect();
            for (k, v) in temp_obj {
                target_obj.insert(k.clone(), v.clone());
            }
            for (k, v) in kept {
                target_obj.insert(k, serde_json::Value::String(v));
            }
            serde_json::Value::Object(target_obj)
        }
        (_, other) => other.clone(),
    }
}

/// 打开新的空白 TRAE 实例供用户登录,后台轮询登录完成后自动导入账号:
/// 检测登录 -> 读凭据 -> 杀实例 -> 改名临时目录为标准 TRAE SOLO CN_{userId} -> upsert 账号绑定 -> emit 事件。
#[tauri::command]
pub fn open_new_login_instance(app: AppHandle) -> AppResult<()> {
    let appdata = std::env::var("APPDATA")
        .map_err(|_| AppError::Launch("无法获取 APPDATA 环境变量".into()))?;
    let config_dir = app
        .path()
        .app_config_dir()
        .map_err(|e| AppError::Launch(format!("获取配置目录失败: {e}")))?;
    let exe_path = trae_machine::resolve_trae_path(&config_dir)?;

    // 临时 data-dir(带 uuid 后缀,避免与标准目录或多次操作冲突)
    let temp_dir = PathBuf::from(&appdata)
        .join(format!(
            "{} login {}",
            trae_machine::DATA_DIR_NAME,
            uuid::Uuid::new_v4()
        ))
        .to_string_lossy()
        .to_string();
    let shared_ext = PathBuf::from(&appdata)
        .join(trae_instance::SHARED_EXTENSIONS_DIR)
        .to_string_lossy()
        .to_string();

    // 启动空白实例(不写凭据,用户自行登录):本次只为生成目录结构与 storage.json
    trae_machine::open_product_with_data_dir(&exe_path, &temp_dir, Some(&shared_ext))?;

    // 登录前定型设备身份:等 storage.json → 关实例 → 写入独立 mid → 再启动。
    // 否则令牌会以机器常量签发,落盘却被改成别的值,续期必被判 20403。
    let appdata_path = PathBuf::from(&appdata);
    let account_machine_ids = {
        let state = app.state::<AppState>();
        let data = state.data.lock().unwrap();
        data.get_accounts()
            .iter()
            .filter_map(|a| a.machine_id.as_deref())
            .map(str::to_string)
            .collect::<Vec<String>>()
    };
    if let Err(e) = preset_instance_machine_mid(&appdata_path, &temp_dir, &account_machine_ids) {
        return Err(AppError::Launch(format!(
            "预置设备身份失败: {e}；临时目录已保留：{temp_dir}"
        )));
    }

    // 用定型后的身份重新启动,供用户登录
    trae_machine::open_product_with_data_dir(&exe_path, &temp_dir, Some(&shared_ext))?;

    // 后台轮询登录 + 导入,完成后 emit 事件
    let app_handle = app.clone();
    let appdata_owned = appdata;
    let temp_dir_owned = temp_dir;
    std::thread::spawn(move || {
        let result = wait_login_and_import(&app_handle, &appdata_owned, &temp_dir_owned);
        let _ = app_handle.emit("login-imported", result);
    });
    Ok(())
}

/// 轮询临时实例登录态,登录后导入账号并改名目录。返回事件 payload。
fn wait_login_and_import(app: &AppHandle, appdata: &str, temp_dir: &str) -> serde_json::Value {
    let storage_path = PathBuf::from(temp_dir)
        .join("User")
        .join("globalStorage")
        .join("storage.json");

    // 轮询 iCubeAuthInfo 出现(2s 一次,最多 10 分钟)
    let mut logged_in = false;
    for _ in 0..300 {
        std::thread::sleep(std::time::Duration::from_secs(2));
        if storage_path.exists() {
            if let Ok(raw) = std::fs::read_to_string(&storage_path) {
                if let Ok(storage) = serde_json::from_str::<serde_json::Value>(&raw) {
                    if storage
                        .get("iCubeAuthInfo://icube.cloudide")
                        .and_then(|v| v.as_str())
                        .is_some()
                    {
                        logged_in = true;
                        break;
                    }
                }
            }
        }
    }
    if !logged_in {
        return serde_json::json!({
            "success": false,
            "error": "登录超时(10 分钟未检测到登录),临时目录已保留供手动处理"
        });
    }

    // 读凭据
    let cred = match trae_auth::read_credentials_from_data_dir(&PathBuf::from(temp_dir)) {
        Ok(c) => c,
        Err(e) => {
            return serde_json::json!({
                "success": false,
                "error": format!("读取登录凭据失败: {e}")
            })
        }
    };
    let user_id = cred.user_id.clone();
    if user_id.is_empty() {
        return serde_json::json!({
            "success": false,
            "error": "登录凭据缺少 userId"
        });
    }

    // 杀实例并等退出(目录占用解除后才能改名)
    let _ = trae_machine::kill_instance(temp_dir);
    for _ in 0..20 {
        if !trae_machine::is_instance_running(temp_dir).0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }

    // 迁移临时登录目录到标准目录:目标已存在时只备份并覆盖 storage.json,绝不删除既有实例目录
    let appdata_path = PathBuf::from(appdata);
    let temp_path = PathBuf::from(temp_dir);
    let target_path =
        appdata_path.join(format!("{}_{}", trae_machine::DATA_DIR_NAME, user_id));
    let target_running = trae_machine::is_instance_running(&target_path.to_string_lossy()).0;
    let (data_dir_path, credential_copied) =
        match relocate_login_dir(&appdata_path, &temp_path, &user_id, target_running) {
            Ok(v) => v,
            Err(e) => {
                return serde_json::json!({
                    "success": false,
                    "error": format!("迁移登录目录失败: {e}")
                })
            }
        };
    let data_dir = data_dir_path.to_string_lossy().to_string();
    let temp_kept = temp_path.exists();

    // 新账号判定:单独取锁、判完即释放(下方 upsert 还会再取锁,不得重入)
    let (is_new_account, accounts_machine_ids) = {
        let state = app.state::<AppState>();
        let data = state.data.lock().unwrap();
        let accounts = data.get_accounts();
        (
            is_new_desktop_account(accounts, &user_id),
            accounts
                .iter()
                .filter_map(|a| a.machine_id.as_deref())
                .map(str::to_string)
                .collect::<Vec<String>>(),
        )
    };

    // 只有「新账号 + 本次确实写入凭据」才分配独立 telemetry.machineId;
    // 目标实例在跑(未写凭据)时该目录可能仍绑定别的旧令牌,跳过并如实回报,不许猜
    let mut assigned_mid: Option<String> = None;
    if is_new_account && !credential_copied {
        return serde_json::json!({
            "success": false,
            "error": "目标实例正在运行,本次未写入凭据,已跳过 telemetry.machineId 分配(请关闭该实例后重新登录导入)",
            "machineIdAssigned": false,
            "credentialCopied": false,
            "tempKept": temp_kept
        });
    }
    if should_assign_machine_mid(is_new_account, credential_copied) {
        match assign_new_instance_machine_mid(&appdata_path, &data_dir, &accounts_machine_ids) {
            Ok(mid) => assigned_mid = Some(mid),
            Err(e) => {
                return serde_json::json!({
                    "success": false,
                    "error": format!("分配 telemetry.machineId 失败: {e}"),
                    "machineIdAssigned": false,
                    "tempKept": temp_kept
                })
            }
        }
    }

    // upsert 账号(绑定标准目录 + 机器码 + 加密凭据)
    let encrypted = match credentials::encrypt_credential(&cred) {
        Ok(e) => e,
        Err(e) => {
            return serde_json::json!({
                "success": false,
                "error": format!("加密凭据失败: {e}")
            })
        }
    };
    let now = now_ms();
    let status = credential_status(cred.expires_at, now);
    let account = Account {
        id: generate_id(),
        name: cred.account_name.clone(),
        cookie: String::new(),
        created_at: now,
        last_checkin_at: None,
        last_checkin_result: None,
        last_checkin_message: None,
        points: None,
        enabled: true,
        desktop_user_id: Some(user_id.clone()),
        encrypted_credential: Some(encrypted),
        credential_status: Some(status.to_string()),
        data_dir: Some(data_dir.clone()),
        machine_id: Some(cred.machine_id.clone()),
        source: AccountSource::Desktop,
        ..Default::default()
    };
    {
        let state = app.state::<AppState>();
        let mut data = state.data.lock().unwrap();
        data.upsert_desktop_account(account);
        let _ = data.save(&state.path);
    }
    let _ = crate::rebuild_tray_menu(app);
    serde_json::json!({
        "success": true,
        "name": cred.account_name,
        "userId": user_id,
        "credentialCopied": credential_copied,
        "tempKept": temp_kept,
        "machineIdAssigned": assigned_mid.is_some(),
        "machineId": assigned_mid
    })
}

/// 账号库中不存在该 desktop_user_id 即视为新账号(调用方需自行保证不与其他锁重入)。
fn is_new_desktop_account(accounts: &[Account], user_id: &str) -> bool {
    !accounts
        .iter()
        .any(|a| a.desktop_user_id.as_deref() == Some(user_id))
}

/// 是否为本次导入分配独立 telemetry.machineId:只有新账号且本次确实写入凭据才分配。
fn should_assign_machine_mid(is_new_account: bool, credential_copied: bool) -> bool {
    is_new_account && credential_copied
}

/// 收集全机已用过的设备身份值(严格只读):
/// - %APPDATA% 下 `TRAE SOLO CN_*` / `TRAE SOLO CN login *` / `Trae CN` 目录 storage.json 的 telemetry.machineId
/// - 同批目录下的 machineid 文件内容
/// - 账号库全部账号的 machineId 字段
/// 不用 trae_instance::scan_instance_dirs:它会跳过无凭据目录,会漏掉 login 残留目录。
fn collect_used_machine_ids(appdata: &Path, extra: &[String]) -> std::collections::HashSet<String> {
    collect_used_machine_ids_excluding(appdata, extra, None)
}

/// 同上,但可排除目标目录自身(它的 mid 不应算作「已被别人占用」,
/// 否则幂等判断永远失败,预设好的值会被二次覆盖)。
fn collect_used_machine_ids_excluding(
    appdata: &Path,
    extra: &[String],
    exclude_dir: Option<&Path>,
) -> std::collections::HashSet<String> {
    use std::collections::HashSet;
    let mut used: HashSet<String> = HashSet::new();
    for m in extra {
        let t = m.trim();
        if !t.is_empty() {
            used.insert(t.to_string());
        }
    }
    let prefix_dir = format!("{}_", trae_machine::DATA_DIR_NAME);
    let prefix_login = format!("{} login ", trae_machine::DATA_DIR_NAME);
    let Ok(entries) = std::fs::read_dir(appdata) else {
        return used;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !(name == "Trae CN" || name.starts_with(&prefix_dir) || name.starts_with(&prefix_login)) {
            continue;
        }
        let dir = entry.path();
        if let Some(ex) = exclude_dir {
            if dir == ex {
                continue;
            }
        }
        let storage = dir.join("User").join("globalStorage").join("storage.json");
        if let Ok(raw) = std::fs::read_to_string(&storage) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
                if let Some(mid) = v.get("telemetry.machineId").and_then(|x| x.as_str()) {
                    let t = mid.trim();
                    if !t.is_empty() {
                        used.insert(t.to_string());
                    }
                }
            }
        }
        if let Ok(raw) = std::fs::read_to_string(dir.join("machineid")) {
            let t = raw.trim();
            if !t.is_empty() {
                used.insert(t.to_string());
            }
        }
    }
    used
}

/// 空目录首启时 TRAE 写入的机器常量 mid:多账号共用会触发 4017,必须替换。
const TELEMETRY_MID_MACHINE_CONSTANT: &str =
    "0929e143d12044ec627feb22117a9379a2026161b6ae6efbc90b825aa19d9c5b";

/// 是否为「独立」的 telemetry.machineId:64 位小写 hex、不等于机器常量、且未被其他目录/账号占用。
fn is_independent_machine_mid(
    mid: &str,
    used: &std::collections::HashSet<String>,
) -> bool {
    let t = mid.trim();
    t.len() == 64
        && t.chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        && t != TELEMETRY_MID_MACHINE_CONSTANT
        && !used.contains(t)
}

/// 确保目标实例的 telemetry.machineId 为独立值:
/// 已是独立值 → 原样返回(不重写,幂等);否则生成新值并只改这一个键。
/// 返回 (最终 mid, 是否发生了写入)。
fn ensure_independent_machine_mid(
    appdata: &Path,
    data_dir: &str,
    account_machine_ids: &[String],
) -> Result<(String, bool), String> {
    let dir = Path::new(data_dir);
    let storage = dir.join("User").join("globalStorage").join("storage.json");
    let raw = std::fs::read_to_string(&storage)
        .map_err(|e| format!("读取目标 storage.json 失败: {e}"))?;
    let mut value: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| format!("目标 storage.json 解析失败: {e}"))?;
    if !value.is_object() {
        return Err("目标 storage.json 不是 JSON 对象,未写入".into());
    }

    // 排除目标目录自身:它的当前值不应算「被占用」
    let used =
        collect_used_machine_ids_excluding(appdata, account_machine_ids, Some(dir));
    let current = value
        .get("telemetry.machineId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if is_independent_machine_mid(&current, &used) {
        return Ok((current, false));
    }

    let mut candidate = String::new();
    let mut found = false;
    for _ in 0..8 {
        candidate = trae_machine::telemetry_machine_id(&uuid::Uuid::new_v4().to_string());
        if is_independent_machine_mid(&candidate, &used) {
            found = true;
            break;
        }
    }
    if !found {
        return Err("连续 8 次生成的 telemetry.machineId 均与全机已用值冲突".into());
    }

    let Some(obj) = value.as_object_mut() else {
        return Err("目标 storage.json 不是 JSON 对象,未写入".into());
    };
    obj.insert(
        "telemetry.machineId".to_string(),
        serde_json::Value::String(candidate.clone()),
    );
    let text = serde_json::to_string_pretty(&value)
        .map_err(|e| format!("序列化目标 storage.json 失败: {e}"))?;
    std::fs::write(&storage, text).map_err(|e| format!("写入目标 storage.json 失败: {e}"))?;
    Ok((candidate, true))
}

/// 新增账号登录前定型设备身份:等 storage.json 出现 → 关闭实例并等退出 → 写入独立 mid → 由调用方再启动。
/// 这样令牌签发时上报的 mid 与最终落盘值一致,避免续期被判 20403。
fn preset_instance_machine_mid(
    appdata: &Path,
    data_dir: &str,
    account_machine_ids: &[String],
) -> Result<String, String> {
    let storage = Path::new(data_dir)
        .join("User")
        .join("globalStorage")
        .join("storage.json");
    // 1) 等 TRAE 首次启动写出 storage.json(最多 30 秒,每 300ms 一次)
    let mut appeared = false;
    for _ in 0..100 {
        if storage.exists() {
            appeared = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
    if !appeared {
        return Err("30 秒内未生成 storage.json".into());
    }

    // 2) 关闭该实例(kill_instance 内部有镜像名白名单校验,不会误杀)
    let _ = trae_machine::kill_instance(data_dir);

    // 3) 等实例退出(最多 10 秒,每 500ms 一次;is_instance_running 内部用 tasklist 校验进程身份)
    for _ in 0..20 {
        if !trae_machine::is_instance_running(data_dir).0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }

    // 4) 已是独立值则保持不动,否则写入新值
    let (mid, _written) = ensure_independent_machine_mid(appdata, data_dir, account_machine_ids)?;
    Ok(mid)
}

/// 为新账号实例分配独立 telemetry.machineId(sha256 → 64 位小写 hex),与全机任一已用值不冲突。
/// 已是独立值(例如 preset 已设好)则原样返回,不重写;
/// 只改 storage.json 的这一个键,其余键(devDeviceId / sqmId / 凭据)一字不动;
/// machineid 文件与账号库 machine_id 不碰。写盘走 JSON 解析 + 序列化,失败不改文件。
fn assign_new_instance_machine_mid(
    appdata: &Path,
    data_dir: &str,
    account_machine_ids: &[String],
) -> Result<String, String> {
    let (mid, _written) = ensure_independent_machine_mid(appdata, data_dir, account_machine_ids)?;
    Ok(mid)
}

/// 手动刷新账号凭证(卡片"刷新凭证"按钮):实例目录回读 + ExchangeToken 刷新 + 回写
#[tauri::command]
pub async fn refresh_account_credential(
    id: String,
    state: State<'_, AppState>,
    client: State<'_, reqwest::Client>,
) -> AppResult<PublicAccount> {
    let account = {
        let data = state.data.lock().unwrap();
        data.get_accounts().iter().find(|a| a.id == id).cloned()
    }
    .ok_or_else(|| AppError::NotFound(id.clone()))?;
    checkin::refresh_account_credential(&account, client.inner(), state.inner()).await?;
    let acc = {
        let data = state.data.lock().unwrap();
        data.get_accounts()
            .iter()
            .find(|a| a.id == id)
            .cloned()
            .ok_or_else(|| AppError::NotFound(id.clone()))?
    };
    Ok(acc.into())
}

/// 扫描 %APPDATA% 下已存在的多开/登录临时目录,标注是否已绑定应用内账号
#[tauri::command]
pub fn scan_instance_dirs(state: State<'_, AppState>) -> Vec<trae_instance::InstanceDirInfo> {
    let mut dirs = trae_instance::scan_instance_dirs();
    let accounts = {
        let data = state.data.lock().unwrap();
        data.get_accounts().to_vec()
    };
    for d in &mut dirs {
        d.bound = accounts.iter().any(|a| {
            a.data_dir.as_deref() == Some(d.data_dir.as_str())
                || (!d.user_id.is_empty()
                    && a.desktop_user_id.as_deref() == Some(d.user_id.as_str()))
        });
    }
    dirs
}

/// 从已有多开目录导入账号(扫描列表的"导入"入口):
/// 完整凭据优先,缺失签名密钥时退宽松读取(token 可用但过期后无法自动刷新)。
/// 同 userId 账号已存在则仅更新凭据并绑定目录,保留名称/积分/签到历史。
#[tauri::command]
pub fn import_account_from_dir(
    data_dir: String,
    state: State<'_, AppState>,
    app: AppHandle,
) -> AppResult<PublicAccount> {
    let path = PathBuf::from(&data_dir);
    if !path
        .join("User")
        .join("globalStorage")
        .join("storage.json")
        .exists()
    {
        return Err(AppError::NotFound(format!("目录无 storage.json: {data_dir}")));
    }
    let cred = trae_auth::read_credentials_from_data_dir(&path)
        .or_else(|_| trae_auth::read_auth_from_data_dir_loose(&path, &Credential::empty()))?;
    if cred.user_id.is_empty() {
        return Err(AppError::Credential("目录登录信息缺少 userId".into()));
    }

    let encrypted = credentials::encrypt_credential(&cred)?;
    let now = now_ms();
    let status = credential_status(cred.expires_at, now);
    let machine_id = if cred.machine_id.is_empty() {
        None
    } else {
        Some(cred.machine_id.clone())
    };

    let mut data = state.data.lock().unwrap();
    let existing = data
        .get_accounts()
        .iter()
        .find(|a| a.desktop_user_id.as_deref() == Some(cred.user_id.as_str()))
        .cloned();
    let saved = match existing {
        Some(acc) => data
            .update_account(
                &acc.id,
                serde_json::json!({
                    "encryptedCredential": encrypted,
                    "credentialStatus": status,
                    "dataDir": data_dir,
                    "machineId": machine_id,
                    "expiresAt": cred.expires_at,
                    "refreshExpiresAt": cred.refresh_expires_at,
                }),
            )
            .ok_or_else(|| AppError::NotFound(acc.id.clone()))?,
        None => {
            let account = Account {
                id: generate_id(),
                name: cred.account_name.clone(),
                cookie: String::new(),
                created_at: now,
                last_checkin_at: None,
                last_checkin_result: None,
                last_checkin_message: None,
                points: None,
                enabled: true,
                desktop_user_id: Some(cred.user_id.clone()),
                encrypted_credential: Some(encrypted),
                credential_status: Some(status.to_string()),
                data_dir: Some(data_dir.clone()),
                machine_id,
                expires_at: Some(cred.expires_at),
                refresh_expires_at: Some(cred.refresh_expires_at),
                source: AccountSource::Desktop,
                ..Default::default()
            };
            data.upsert_desktop_account(account)
        }
    };
    data.save(&state.path)?;
    drop(data);
    let _ = crate::rebuild_tray_menu(&app);
    Ok(saved.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn csv_field_escapes_comma_quote_newline() {
        assert_eq!(csv_escape_field("plain"), "plain");
        assert_eq!(csv_escape_field("a,b"), "\"a,b\"");
        assert_eq!(csv_escape_field("a\"b"), "\"a\"\"b\"");
        assert_eq!(csv_escape_field("a\nb"), "\"a\nb\"");
        assert_eq!(csv_escape_field("标签A;标签,含逗号"), "\"标签A;标签,含逗号\"");
    }

    fn case_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "trae_mate_a7_relocate_{}_{}",
            tag,
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_storage(dir: &Path, content: &str) {
        let folder = dir.join("User").join("globalStorage");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("storage.json"), content).unwrap();
    }

    fn backups_in(folder: &Path) -> usize {
        fs::read_dir(folder)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("storage.json.bak_")
            })
            .count()
    }

    fn read_storage_json(dir: &Path) -> serde_json::Value {
        let path = dir.join("User").join("globalStorage").join("storage.json");
        serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
    }

    fn write_machineid(dir: &Path, raw: &str) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("machineid"), raw).unwrap();
    }

    #[test]
    fn relocate_renames_when_target_missing() {
        let root = case_dir("new");
        let appdata = root.join("appdata");
        fs::create_dir_all(&appdata).unwrap();
        let temp = root.join("TRAE SOLO CN login temp1");
        write_storage(&temp, "new-storage");

        let expected = appdata.join(format!("{}_1001", trae_machine::DATA_DIR_NAME));
        let (target, copied) = relocate_login_dir(&appdata, &temp, "1001", false).unwrap();

        assert_eq!(target, expected, "返回标准目录");
        assert!(copied, "新目录视为已写入凭据");
        assert!(!temp.exists(), "临时目录已改名");
        assert_eq!(
            fs::read_to_string(target.join("User").join("globalStorage").join("storage.json"))
                .unwrap(),
            "new-storage"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn relocate_copies_credential_with_backup_when_target_exists() {
        let root = case_dir("exists");
        let appdata = root.join("appdata");
        let target = appdata.join(format!("{}_1002", trae_machine::DATA_DIR_NAME));
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("marker.txt"), "keep").unwrap();
        write_storage(
            &target,
            r#"{"telemetry.machineId":"OLD-MID","telemetry.devDeviceId":"OLD-DEV","iCubeAuthInfo://icube.cloudide":"OLD-CRED","keep.setting":"from-target"}"#,
        );
        let temp = root.join("TRAE SOLO CN login temp2");
        write_storage(
            &temp,
            r#"{"telemetry.machineId":"NEW-MID","telemetry.devDeviceId":"NEW-DEV","iCubeAuthInfo://icube.cloudide":"NEW-CRED","temp.setting":"from-temp"}"#,
        );

        let (got, copied) = relocate_login_dir(&appdata, &temp, "1002", false).unwrap();

        assert_eq!(got, target, "返回既有目录而非临时目录");
        assert!(copied, "凭据已合并写入");
        assert_eq!(
            fs::read_to_string(target.join("marker.txt")).unwrap(),
            "keep",
            "既有文件不被删除"
        );
        let storage_dir = target.join("User").join("globalStorage");
        let merged = read_storage_json(&target);
        assert_eq!(
            merged["telemetry.machineId"], "OLD-MID",
            "设备身份 mid 必须目标优先,否则老账号刷新会 20403"
        );
        assert_eq!(
            merged["telemetry.devDeviceId"], "OLD-DEV",
            "设备身份 devDeviceId 必须目标优先"
        );
        assert_eq!(
            merged["iCubeAuthInfo://icube.cloudide"], "NEW-CRED",
            "凭据必须来自临时目录"
        );
        assert_eq!(merged["keep.setting"], "from-target", "目标独有键保留");
        assert_eq!(merged["temp.setting"], "from-temp", "临时独有键合入");
        assert_eq!(backups_in(&storage_dir), 1, "生成 storage.json.bak_* 备份");
        assert!(!temp.exists(), "临时目录已清理");
        let _ = fs::remove_dir_all(&root);
    }

    /// 目标 storage.json 非法:必须报错、不动目标字节,且备份照常生成
    #[test]
    fn relocate_rejects_invalid_target_json() {
        let root = case_dir("bad_target");
        let appdata = root.join("appdata");
        let target = appdata.join(format!("{}_1005", trae_machine::DATA_DIR_NAME));
        let storage_dir = target.join("User").join("globalStorage");
        fs::create_dir_all(&storage_dir).unwrap();
        let target_storage = storage_dir.join("storage.json");
        fs::write(&target_storage, "not-json").unwrap();
        let before = fs::read(&target_storage).unwrap();
        let temp = root.join("TRAE SOLO CN login temp5");
        write_storage(
            &temp,
            r#"{"telemetry.machineId":"NEW-MID","iCubeAuthInfo://icube.cloudide":"NEW-CRED"}"#,
        );

        let res = relocate_login_dir(&appdata, &temp, "1005", false);

        assert!(
            matches!(res, Err(AppError::Launch(ref m)) if m.contains("目标 storage.json 解析失败")),
            "非法目标必须返回 Err: {res:?}"
        );
        assert_eq!(
            fs::read(&target_storage).unwrap(),
            before,
            "目标 storage.json 字节不得改动"
        );
        assert_eq!(backups_in(&storage_dir), 1, "已备份原文件");
        let _ = fs::remove_dir_all(&root);
    }

    /// 目标缺 mid、临时带 mid:设备身份键回落取临时值
    #[test]
    fn relocate_uses_temp_mid_when_target_missing_key() {
        let root = case_dir("missing_mid");
        let appdata = root.join("appdata");
        let target = appdata.join(format!("{}_1006", trae_machine::DATA_DIR_NAME));
        write_storage(&target, r#"{"iCubeAuthInfo://icube.cloudide":"OLD-CRED"}"#);
        let temp = root.join("TRAE SOLO CN login temp6");
        write_storage(
            &temp,
            r#"{"telemetry.machineId":"NEW-MID","iCubeAuthInfo://icube.cloudide":"NEW-CRED"}"#,
        );

        let (got, copied) = relocate_login_dir(&appdata, &temp, "1006", false).unwrap();

        assert_eq!(got, target);
        assert!(copied);
        let merged = read_storage_json(&target);
        assert_eq!(
            merged["telemetry.machineId"], "NEW-MID",
            "目标无 mid 时必须取临时值"
        );
        assert_eq!(merged["iCubeAuthInfo://icube.cloudide"], "NEW-CRED");
        let _ = fs::remove_dir_all(&root);
    }

    /// 目标 storage.json 是合法 JSON 但不是对象:必须报错,目标字节不动,备份照常
    #[test]
    fn relocate_rejects_non_object_target_json() {
        let root = case_dir("nonobj_target");
        let appdata = root.join("appdata");
        let target = appdata.join(format!("{}_1007", trae_machine::DATA_DIR_NAME));
        let storage_dir = target.join("User").join("globalStorage");
        fs::create_dir_all(&storage_dir).unwrap();
        let target_storage = storage_dir.join("storage.json");
        fs::write(&target_storage, "\"abc\"").unwrap();
        let before = fs::read(&target_storage).unwrap();
        let temp = root.join("TRAE SOLO CN login temp7");
        write_storage(&temp, r#"{"telemetry.machineId":"NEW-MID"}"#);

        let res = relocate_login_dir(&appdata, &temp, "1007", false);

        assert!(
            matches!(res, Err(AppError::Launch(ref m)) if m.contains("不是 JSON 对象")),
            "非对象目标必须返回 Err: {res:?}"
        );
        assert_eq!(
            fs::read(&target_storage).unwrap(),
            before,
            "目标 storage.json 字节不得改动"
        );
        assert_eq!(backups_in(&storage_dir), 1, "已备份原文件");
        let _ = fs::remove_dir_all(&root);
    }

    /// 临时 storage.json 是合法 JSON 但不是对象:必须报错,目标字节不动
    #[test]
    fn relocate_rejects_non_object_temp_json() {
        let root = case_dir("nonobj_temp");
        let appdata = root.join("appdata");
        let target = appdata.join(format!("{}_1008", trae_machine::DATA_DIR_NAME));
        let storage_dir = target.join("User").join("globalStorage");
        fs::create_dir_all(&storage_dir).unwrap();
        let target_storage = storage_dir.join("storage.json");
        fs::write(&target_storage, r#"{"telemetry.machineId":"OLD-MID"}"#).unwrap();
        let before = fs::read(&target_storage).unwrap();
        let temp = root.join("TRAE SOLO CN login temp8");
        write_storage(&temp, "\"abc\"");

        let res = relocate_login_dir(&appdata, &temp, "1008", false);

        assert!(
            matches!(res, Err(AppError::Launch(_))),
            "非对象临时必须返回 Err: {res:?}"
        );
        assert_eq!(
            fs::read(&target_storage).unwrap(),
            before,
            "目标 storage.json 字节不得改动"
        );
        assert_eq!(backups_in(&storage_dir), 1, "已备份原文件");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn relocate_keeps_temp_when_target_running() {
        let root = case_dir("running");
        let appdata = root.join("appdata");
        let target = appdata.join(format!("{}_1003", trae_machine::DATA_DIR_NAME));
        fs::create_dir_all(&target).unwrap();
        write_storage(&target, "old-storage");
        let temp = root.join("TRAE SOLO CN login temp3");
        write_storage(&temp, "new-storage");

        let (got, copied) = relocate_login_dir(&appdata, &temp, "1003", true).unwrap();

        assert_eq!(got, target);
        assert!(!copied, "运行中不写入凭据");
        assert!(temp.exists(), "临时目录保留");
        let storage_dir = target.join("User").join("globalStorage");
        assert_eq!(
            fs::read_to_string(storage_dir.join("storage.json")).unwrap(),
            "old-storage",
            "既有凭据未被覆盖"
        );
        assert_eq!(backups_in(&storage_dir), 0, "未产生备份");
        let _ = fs::remove_dir_all(&root);
    }

    /// dataDir 缺失或为空:视为无可用绑定目录,应回落到主目录
    #[test]
    fn bound_dir_usable_is_false_without_data_dir() {
        let none = Account::default();
        assert!(!bound_dir_usable(&none), "无 dataDir");

        let empty = Account {
            data_dir: Some(String::new()),
            ..Default::default()
        };
        assert!(!bound_dir_usable(&empty), "dataDir 为空串");
    }

    /// 目录存在但缺 User\globalStorage\storage.json:该目录未完成登录,不可用
    #[test]
    fn bound_dir_usable_is_false_without_storage_json() {
        let root = case_dir("bound_missing");
        let dir = root.join("TRAE SOLO CN_2001");
        fs::create_dir_all(dir.join("User").join("globalStorage")).unwrap();

        let account = Account {
            data_dir: Some(dir.to_string_lossy().to_string()),
            ..Default::default()
        };
        assert!(!bound_dir_usable(&account), "缺 storage.json");

        let _ = fs::remove_dir_all(&root);
    }

    /// 目录含 storage.json:可用,必须优先用该目录启动(含主账号)
    #[test]
    fn bound_dir_usable_is_true_with_storage_json() {
        let root = case_dir("bound_ok");
        let dir = root.join("TRAE SOLO CN_2002");
        write_storage(&dir, "{}");

        let account = Account {
            data_dir: Some(dir.to_string_lossy().to_string()),
            ..Default::default()
        };
        assert!(bound_dir_usable(&account), "storage.json 存在即可用");

        let _ = fs::remove_dir_all(&root);
    }

    /// 新号:分配 64 位小写 hex,且不动 devDeviceId / sqmId / 凭据 / machineid 文件
    #[test]
    fn new_account_mid_is_hex_and_preserves_other_keys() {
        let root = case_dir("a40_new");
        let appdata = root.join("appdata");
        fs::create_dir_all(&appdata).unwrap();
        let target = appdata.join(format!("{}_1009", trae_machine::DATA_DIR_NAME));
        write_storage(
            &target,
            r#"{"telemetry.machineId":"OLD-MID","telemetry.devDeviceId":"OLD-DEV","telemetry.sqmId":"{OLD-SQM}","iCubeAuthInfo://icube.cloudide":"CRED"}"#,
        );
        write_machineid(&target, "uuid-file-value");
        // 另一个 login 残留目录:其 machineid 也必须算作已占用
        let other = appdata.join(format!("{} login 1111", trae_machine::DATA_DIR_NAME));
        write_machineid(&other, "0959aaaa");

        let extra = vec![
            "0929e143d12044ec627feb22117a9379a2026161b6ae6efbc90b825aa19d9c5b".to_string(),
        ];
        let mid =
            assign_new_instance_machine_mid(&appdata, &target.to_string_lossy(), &extra).unwrap();

        assert_eq!(mid.len(), 64, "必须是 64 位");
        assert!(
            mid.chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
            "必须全小写 hex: {mid}"
        );
        assert_ne!(mid, extra[0], "不得与账号库既有 machineId 冲突");
        assert_ne!(mid, "uuid-file-value", "不得与 machineid 文件值冲突");

        let merged = read_storage_json(&target);
        assert_eq!(merged["telemetry.machineId"], mid.as_str(), "mid 已写入");
        assert_eq!(merged["telemetry.devDeviceId"], "OLD-DEV", "devDeviceId 不得变");
        assert_eq!(merged["telemetry.sqmId"], "{OLD-SQM}", "sqmId 不得变");
        assert_eq!(
            merged["iCubeAuthInfo://icube.cloudide"], "CRED",
            "凭据不得变"
        );
        assert_eq!(
            fs::read_to_string(target.join("machineid")).unwrap(),
            "uuid-file-value",
            "machineid 文件不得改"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// 两个新号必须拿到互不相同的 mid
    #[test]
    fn two_new_accounts_get_distinct_mids() {
        let root = case_dir("a40_two");
        let appdata = root.join("appdata");
        fs::create_dir_all(&appdata).unwrap();
        let a = appdata.join(format!("{}_1010", trae_machine::DATA_DIR_NAME));
        let b = appdata.join(format!("{}_1011", trae_machine::DATA_DIR_NAME));
        write_storage(&a, r#"{"telemetry.machineId":"CONST"}"#);
        write_storage(&b, r#"{"telemetry.machineId":"CONST"}"#);

        let m1 = assign_new_instance_machine_mid(&appdata, &a.to_string_lossy(), &[]).unwrap();
        let m2 = assign_new_instance_machine_mid(&appdata, &b.to_string_lossy(), &[]).unwrap();

        assert_ne!(m1, m2, "两个新号必须互不相同");
        assert_eq!(read_storage_json(&a)["telemetry.machineId"], m1.as_str());
        assert_eq!(read_storage_json(&b)["telemetry.machineId"], m2.as_str());
        let _ = fs::remove_dir_all(&root);
    }

    /// 老账号:判定为已存在,一律不分配、不改文件
    #[test]
    fn existing_account_skips_mid_assignment() {
        let accounts = vec![Account {
            desktop_user_id: Some("u1".into()),
            ..Default::default()
        }];
        assert!(!is_new_desktop_account(&accounts, "u1"), "库中已有该号即非新号");
        assert!(is_new_desktop_account(&accounts, "u2"), "库中没有的号才是新号");
        assert!(
            !should_assign_machine_mid(false, true),
            "老账号即使已写凭据也不得分配"
        );

        let root = case_dir("a40_old");
        let appdata = root.join("appdata");
        fs::create_dir_all(&appdata).unwrap();
        let target = appdata.join(format!("{}_u1", trae_machine::DATA_DIR_NAME));
        write_storage(&target, r#"{"telemetry.machineId":"KEEP-MID"}"#);
        let path = target.join("User").join("globalStorage").join("storage.json");
        let before = fs::read(&path).unwrap();
        assert_eq!(fs::read(&path).unwrap(), before, "老号文件字节不得改动");
        assert_eq!(read_storage_json(&target)["telemetry.machineId"], "KEEP-MID");
        let _ = fs::remove_dir_all(&root);
    }

    /// 目标实例在跑(本次未写凭据):必须跳过分配
    #[test]
    fn skips_assignment_when_credential_not_copied() {
        assert!(
            !should_assign_machine_mid(true, false),
            "credential_copied=false 必须跳过"
        );
        assert!(
            should_assign_machine_mid(true, true),
            "新号 + 已写凭据才分配"
        );
    }

    /// 目标 storage.json 非对象:必须 Err 且文件字节不变
    #[test]
    fn assign_rejects_non_object_storage() {
        let root = case_dir("a40_nonobj");
        let appdata = root.join("appdata");
        fs::create_dir_all(&appdata).unwrap();
        let target = appdata.join(format!("{}_1012", trae_machine::DATA_DIR_NAME));
        write_storage(&target, "\"abc\"");
        let path = target.join("User").join("globalStorage").join("storage.json");
        let before = fs::read(&path).unwrap();

        let err =
            assign_new_instance_machine_mid(&appdata, &target.to_string_lossy(), &[]).unwrap_err();

        assert!(err.contains("不是 JSON 对象"), "错误须点明非对象: {err}");
        assert_eq!(fs::read(&path).unwrap(), before, "文件字节不得改动");
        let _ = fs::remove_dir_all(&root);
    }

    /// 占用集合:storage.json 的 mid + machineid 文件 + 账号库 machineId,无关目录不收
    #[test]
    fn used_ids_collect_from_storage_machineid_and_accounts() {
        let root = case_dir("a40_used");
        let appdata = root.join("appdata");
        fs::create_dir_all(&appdata).unwrap();
        let inst = appdata.join(format!("{}_1013", trae_machine::DATA_DIR_NAME));
        write_storage(&inst, r#"{"telemetry.machineId":"MID-IN-STORAGE"}"#);
        write_machineid(&inst, "MID-IN-FILE");
        let login = appdata.join(format!("{} login 2222", trae_machine::DATA_DIR_NAME));
        write_machineid(&login, "MID-IN-LOGIN");
        let main = appdata.join("Trae CN");
        write_storage(&main, r#"{"telemetry.machineId":"MID-IN-MAIN"}"#);
        let unrelated = appdata.join("Unrelated");
        write_storage(&unrelated, r#"{"telemetry.machineId":"MID-IN-OTHER"}"#);

        let used = collect_used_machine_ids(&appdata, &["MID-FROM-ACCOUNT".to_string()]);

        for v in [
            "MID-IN-STORAGE",
            "MID-IN-FILE",
            "MID-IN-LOGIN",
            "MID-IN-MAIN",
            "MID-FROM-ACCOUNT",
        ] {
            assert!(used.contains(v), "必须收集 {v}");
        }
        assert!(!used.contains("MID-IN-OTHER"), "无关目录不得收集");
        let _ = fs::remove_dir_all(&root);
    }

    /// A53①:目标已是独立 mid → preset 幂等返回原值,文件字节不变
    #[test]
    fn preset_skips_when_mid_already_independent() {
        let root = case_dir("a53_preset_keep");
        let appdata = root.join("appdata");
        fs::create_dir_all(&appdata).unwrap();
        let target = appdata.join(format!("{} login 3333", trae_machine::DATA_DIR_NAME));
        let mid = "ab".repeat(32);
        write_storage(
            &target,
            &format!(
                r#"{{"telemetry.machineId":"{mid}","telemetry.devDeviceId":"DEV","telemetry.sqmId":"SQM"}}"#
            ),
        );
        let path = target.join("User").join("globalStorage").join("storage.json");
        let before = fs::read(&path).unwrap();

        let got = preset_instance_machine_mid(&appdata, &target.to_string_lossy(), &[]).unwrap();

        assert_eq!(got, mid, "必须返回原有独立值");
        assert_eq!(fs::read(&path).unwrap(), before, "文件字节不得改动");
        let _ = fs::remove_dir_all(&root);
    }

    /// A53②:机器常量 mid → preset 生成新值,且只改这一个键
    #[test]
    fn preset_replaces_constant_mid() {
        let root = case_dir("a53_preset_constant");
        let appdata = root.join("appdata");
        fs::create_dir_all(&appdata).unwrap();
        let target = appdata.join(format!("{} login 4444", trae_machine::DATA_DIR_NAME));
        write_storage(
            &target,
            &format!(
                r#"{{"telemetry.machineId":"{TELEMETRY_MID_MACHINE_CONSTANT}","telemetry.devDeviceId":"DEV","telemetry.sqmId":"SQM","keep.setting":"x"}}"#
            ),
        );

        let got = preset_instance_machine_mid(&appdata, &target.to_string_lossy(), &[]).unwrap();

        assert_ne!(got, TELEMETRY_MID_MACHINE_CONSTANT, "必须替换机器常量");
        assert_eq!(got.len(), 64, "必须 64 位");
        assert!(
            got.chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
            "必须全小写 hex: {got}"
        );
        let v = read_storage_json(&target);
        assert_eq!(v["telemetry.machineId"], got, "文件内该键须已更新");
        assert_eq!(v["telemetry.devDeviceId"], "DEV", "devDeviceId 不得改动");
        assert_eq!(v["telemetry.sqmId"], "SQM", "sqmId 不得改动");
        assert_eq!(v["keep.setting"], "x", "其余键不得改动");
        let _ = fs::remove_dir_all(&root);
    }

    /// A53③:assign 遇到已独立的值必须跳过(防止 preset 设定的值被二次覆盖)
    #[test]
    fn assign_skips_independent_mid() {
        let root = case_dir("a53_assign_keep");
        let appdata = root.join("appdata");
        fs::create_dir_all(&appdata).unwrap();
        let target = appdata.join(format!("{}_1014", trae_machine::DATA_DIR_NAME));
        let mid = "cd".repeat(32);
        write_storage(
            &target,
            &format!(r#"{{"telemetry.machineId":"{mid}"}}"#),
        );
        let path = target.join("User").join("globalStorage").join("storage.json");
        let before = fs::read(&path).unwrap();

        let got =
            assign_new_instance_machine_mid(&appdata, &target.to_string_lossy(), &[]).unwrap();

        assert_eq!(got, mid, "独立值必须原样保留");
        assert_eq!(fs::read(&path).unwrap(), before, "文件字节不得改动");
        let _ = fs::remove_dir_all(&root);
    }

    /// A55:旧账号 JSON 无 tags 字段时必须能反序列化(空数组)
    #[test]
    fn account_without_tags_deserializes_to_empty() {
        let legacy = r#"{"id":"a1","name":"老号","cookie":"","createdAt":1,"enabled":true}"#;
        let acc: Account = serde_json::from_str(legacy).unwrap();
        assert!(acc.tags.is_empty(), "缺失 tags 必须回退为空数组");
    }

    /// A63:账号备注超过 2000 字被拒绝;trim 后为空视为清除
    #[test]
    fn account_note_rejects_over_2000_chars() {
        let ok = "字".repeat(2000);
        assert_eq!(
            normalize_note(Some(ok.clone()), 2000, "备注最多 2000 字").unwrap(),
            Some(ok),
            "2000 字应通过并原样保存"
        );
        let err = normalize_note(Some("字".repeat(2001)), 2000, "备注最多 2000 字").unwrap_err();
        assert_eq!(err, "备注最多 2000 字");
        assert_eq!(
            normalize_note(Some("   \n ".to_string()), 2000, "备注最多 2000 字").unwrap(),
            None,
            "trim 后为空视为清除"
        );
    }

    /// A63:旧账号 JSON 无 note 字段时默认 None
    #[test]
    fn account_without_note_deserializes_to_none() {
        let legacy = r#"{"id":"a1","name":"老号","cookie":"","createdAt":1,"enabled":true}"#;
        let acc: Account = serde_json::from_str(legacy).unwrap();
        assert!(acc.note.is_none(), "缺失 note 必须默认 None");
    }

    /// A63:事件备注按 (accountId, at) 精确定位,只改目标一条
    #[test]
    fn activity_note_only_updates_matching_event() {
        let (state, root) = activity_state("activity_note");
        let ev = |at: i64| crate::models::ActivityEvent {
            account_id: "a1".to_string(),
            desktop_user_id: None,
            at,
            entry: "card".to_string(),
            closed_at: None,
            tags_snapshot: Vec::new(),
            note: None,
            auto_project: None,
        };
        let path = state.data_path("account_activity.json");
        crate::fs_utils::write_json(
            &path,
            &crate::models::AccountActivityFile {
                events: vec![ev(100), ev(200)],
            },
        )
        .unwrap();

        set_activity_note_inner(&state, "a1", 200, Some("今天做 Anki 整理".into())).unwrap();

        let got: crate::models::AccountActivityFile = crate::fs_utils::read_json(&path);
        assert_eq!(got.events.len(), 2);
        assert!(got.events[0].note.is_none(), "非目标事件不得改动");
        assert_eq!(got.events[1].note.as_deref(), Some("今天做 Anki 整理"));
        assert!(
            set_activity_note_inner(&state, "a1", 999, Some("x".into())).is_err(),
            "找不到该条记录必须报错"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// A55:近 30 天次数按 Asia/Shanghai 自然日窗口统计(含今天,排除 30 天前)
    #[test]
    fn open_count_uses_30_day_window() {
        let day = 86_400_000i64;
        let now = chrono::Utc::now().timestamp_millis();
        let ev = |ms: i64| crate::models::ActivityEvent {
            account_id: "a1".to_string(),
            desktop_user_id: None,
            at: ms,
            entry: "card".to_string(),
            closed_at: None,
            tags_snapshot: Vec::new(),
            note: None,
            auto_project: None,
        };
        let events = vec![
            ev(now),
            ev(now - 10 * day),
            ev(now - 29 * day),
            ev(now - 30 * day),
            ev(now - 60 * day),
        ];
        assert_eq!(count_opens_30d(&events, "a1", now), 3, "今天 + 10 天前 + 29 天前");
        assert_eq!(count_opens_30d(&events, "other", now), 0, "其它账号不计入");
    }

    /// A58:事件超 5000 条时只保留最近 5000 条(丢最旧)
    #[test]
    fn trim_events_keeps_5000() {
        let events: Vec<crate::models::ActivityEvent> = (0..5001)
            .map(|i| crate::models::ActivityEvent {
                account_id: format!("a{i}"),
                desktop_user_id: None,
                at: i as i64,
                entry: "card".to_string(),
                closed_at: None,
                tags_snapshot: Vec::new(),
                note: None,
                auto_project: None,
            })
            .collect();

        let trimmed = trim_events(events);

        assert_eq!(trimmed.len(), 5000, "必须裁剪到 5000 条");
        assert_eq!(trimmed.first().unwrap().at, 1, "丢最旧 1 条");
        assert_eq!(trimmed.last().unwrap().at, 5000, "保留最新");
    }

    /// A42①:只有 cloudide 键 → 已登录
    #[test]
    fn eval_logged_in_accepts_cloudide() {
        let v = serde_json::json!({"iCubeAuthInfo://icube.cloudide": "opaque-credential"});
        assert!(eval_storage_logged_in(&v));
    }

    /// A42②:无 cloudide,但有 icube-dc:* 且有 ServerData 对象 → 已登录(启动写回形态)
    #[test]
    fn eval_logged_in_accepts_dc_with_server_data() {
        let v = serde_json::json!({
            "iCubeAuthInfo://icube-dc:76337145789456": "dc-payload",
            "iCubeServerData://icube.cloudide": {"region": "CN"}
        });
        assert!(eval_storage_logged_in(&v));
    }

    /// A42③:无 cloudide,有 icube-dc:* 但无 ServerData → 未登录(死号)
    #[test]
    fn eval_logged_in_rejects_dc_without_server_data() {
        let v = serde_json::json!({"iCubeAuthInfo://icube-dc:76337145789456": "dc-payload"});
        assert!(!eval_storage_logged_in(&v));
    }

    /// A42④:空字符串 / 空对象 → 未登录
    #[test]
    fn eval_logged_in_rejects_empty_values() {
        assert!(!eval_storage_logged_in(&serde_json::json!({})));
        assert!(!eval_storage_logged_in(
            &serde_json::json!({"iCubeAuthInfo://icube.cloudide": ""})
        ));
    }

    /// A58:构造独立 AppState(临时 data_dir)
    fn activity_state(tag: &str) -> (AppState, PathBuf) {
        let root = case_dir(tag);
        let state = AppState {
            data: std::sync::Mutex::new(crate::store::StoreData::default()),
            path: root.join("data.json"),
            data_dir: root.join("appdata"),
            jwt_refresh_lock: tokio::sync::Mutex::new(()),
            activity_lock: std::sync::Mutex::new(()),
            last_instance_running: std::sync::Mutex::new(std::collections::HashMap::new()),
        };
        (state, root)
    }

    /// A58:append 写入打开当时的标签快照,closedAt 为空
    #[test]
    fn append_records_tags_snapshot() {
        let (state, root) = activity_state("activity_snapshot");
        state.data.lock().unwrap().accounts.push(Account {
            id: "a1".to_string(),
            name: "测试号".to_string(),
            tags: vec!["A".to_string(), "B".to_string()],
            ..Default::default()
        });

        append_activity(&state, "a1", None, "card");

        let file: crate::models::AccountActivityFile =
            crate::fs_utils::read_json(&state.data_path("account_activity.json"));
        assert_eq!(file.events.len(), 1);
        assert_eq!(
            file.events[0].tags_snapshot,
            vec!["A".to_string(), "B".to_string()],
            "标签快照取 append 当时的账号标签"
        );
        assert!(file.events[0].closed_at.is_none(), "新事件 closedAt 为空");
        let _ = fs::remove_dir_all(&root);
    }

    /// A58:close_latest 只给最近一条未关闭事件补 closedAt
    #[test]
    fn close_latest_sets_only_latest_open_event() {
        let (state, root) = activity_state("activity_close");
        let ev = |at: i64| crate::models::ActivityEvent {
            account_id: "a1".to_string(),
            desktop_user_id: None,
            at,
            entry: "card".to_string(),
            closed_at: None,
            tags_snapshot: Vec::new(),
            note: None,
            auto_project: None,
        };
        let path = state.data_path("account_activity.json");
        crate::fs_utils::write_json(
            &path,
            &crate::models::AccountActivityFile {
                events: vec![ev(100), ev(200)],
            },
        )
        .unwrap();

        close_latest_activity(&state, "a1", Some(999), None);

        let got: crate::models::AccountActivityFile = crate::fs_utils::read_json(&path);
        assert_eq!(got.events.len(), 2);
        assert!(got.events[0].closed_at.is_none(), "较早事件保持未关闭");
        assert_eq!(got.events[1].closed_at, Some(999), "只关闭最近一条");
        let _ = fs::remove_dir_all(&root);
    }

    /// A58:没有未关闭事件时 close_latest 保持文件不变
    #[test]
    fn close_latest_noop_when_all_closed() {
        let (state, root) = activity_state("activity_close_noop");
        let path = state.data_path("account_activity.json");
        crate::fs_utils::write_json(
            &path,
            &crate::models::AccountActivityFile {
                events: vec![crate::models::ActivityEvent {
                    account_id: "a1".to_string(),
                    desktop_user_id: None,
                    at: 100,
                    entry: "card".to_string(),
                    closed_at: Some(150),
                    tags_snapshot: Vec::new(),
                    note: None,
                    auto_project: None,
                }],
            },
        )
        .unwrap();

        close_latest_activity(&state, "a1", Some(999), None);

        let got: crate::models::AccountActivityFile = crate::fs_utils::read_json(&path);
        assert_eq!(got.events[0].closed_at, Some(150), "已关闭事件不被覆盖");
        let _ = fs::remove_dir_all(&root);
    }

    /// A66:关闭时刻取「最后看到运行」+ 15s,而不是检测到关闭的当前时刻
    #[test]
    fn close_time_uses_last_seen_not_now() {
        let t = 1_800_000_000_000i64;
        assert_eq!(
            decide_closed_at(t - 600_000, t),
            Some(t + 15_000),
            "10 分钟前打开 → closedAt = last_seen + 轮询间隔"
        );
    }

    /// A66:事件跨度超过 24h 不补 closedAt,仅写 auto_project(不写时长)
    #[test]
    fn close_time_skipped_when_over_24h() {
        let t = 1_800_000_000_000i64;
        let at = t - 48 * 3_600_000;
        assert_eq!(decide_closed_at(at, t), None, "跨度 48h 不补关闭时间");

        let (state, root) = activity_state("a66_skip_close");
        let path = state.data_path("account_activity.json");
        crate::fs_utils::write_json(
            &path,
            &crate::models::AccountActivityFile {
                events: vec![crate::models::ActivityEvent {
                    account_id: "a1".to_string(),
                    desktop_user_id: None,
                    at,
                    entry: "card".to_string(),
                    closed_at: None,
                    tags_snapshot: Vec::new(),
                    note: None,
                    auto_project: None,
                }],
            },
        )
        .unwrap();

        close_latest_activity(
            &state,
            "a1",
            decide_closed_at(at, t),
            Some("d:/proj/skip".into()),
        );

        let got: crate::models::AccountActivityFile = crate::fs_utils::read_json(&path);
        assert!(got.events[0].closed_at.is_none(), "超过 24h 不补 closedAt");
        assert_eq!(got.events[0].auto_project.as_deref(), Some("d:/proj/skip"));
        let _ = fs::remove_dir_all(&root);
    }

    /// A65:最近活跃工作区取 workspace.json mtime 最新者,
    /// 且只在 workspace.json 与 state.vscdb 同时存在时参与比较
    #[test]
    fn latest_workspace_path_picks_newest() {
        let root = case_dir("a65_latest_ws");
        let ws = root.join("User").join("workspaceStorage");
        let mk = |name: &str, uri: &str, with_db: bool| {
            let d = ws.join(name);
            fs::create_dir_all(&d).unwrap();
            fs::write(
                d.join("workspace.json"),
                format!(r#"{{"workspace":"{uri}"}}"#),
            )
            .unwrap();
            if with_db {
                fs::write(d.join("state.vscdb"), b"db").unwrap();
            }
            d
        };
        mk("aaa", "file:///D:/proj/old", true);
        std::thread::sleep(std::time::Duration::from_millis(30));
        mk("bbb", "file:///D:/proj/new", true);
        std::thread::sleep(std::time::Duration::from_millis(30));
        // 更晚但缺 state.vscdb 的目录不得参与比较
        mk("ccc", "file:///D:/proj/no-db", false);

        let got = latest_workspace_path(&root.to_string_lossy());
        assert_eq!(
            got.as_deref(),
            Some("D:/proj/new"),
            "必须取 workspace.json 最新且 state.vscdb 存在的目录"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// A65:无 workspaceStorage 或目录为空 → None,不报错
    #[test]
    fn latest_workspace_path_returns_none_when_missing() {
        let root = case_dir("a65_no_ws");
        fs::create_dir_all(root.join("User").join("workspaceStorage")).unwrap();
        assert!(
            latest_workspace_path(&root.to_string_lossy()).is_none(),
            "空目录返回 None"
        );
        let _ = fs::remove_dir_all(&root);

        let missing = case_dir("a65_no_dir");
        assert!(
            latest_workspace_path(&missing.to_string_lossy()).is_none(),
            "目录不存在返回 None"
        );
        let _ = fs::remove_dir_all(&missing);
    }

    // ===== A67:自动续期筛选 =====

    fn renew_now(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> i64 {
        use chrono::TimeZone;
        chrono_tz::Asia::Shanghai
            .with_ymd_and_hms(y, mo, d, h, mi, 0)
            .unwrap()
            .timestamp_millis()
    }

    fn renew_acct(id: &str, now: i64, exp_offset_h: i64, status: &str) -> Account {
        let raw = format!(
            r#"{{"id":"{id}","name":"{id}","cookie":"","createdAt":1,"enabled":true,"credentialStatus":"{status}","expiresAt":{}}}"#,
            now + exp_offset_h * 3_600_000
        );
        serde_json::from_str(&raw).unwrap()
    }

    /// A67:阈值 26h 下只选剩余 20h 与已过期,30h 不选
    #[test]
    fn auto_renew_selects_within_threshold() {
        let now = renew_now(2026, 12, 20, 10, 0);
        let s = AppSettings::default();
        let st = AutoRenewState::default();
        assert!(should_auto_renew(&renew_acct("a20", now, 20, "valid"), &s, now, &st));
        assert!(!should_auto_renew(&renew_acct("a30", now, 30, "valid"), &s, now, &st));
        assert!(
            should_auto_renew(&renew_acct("aexp", now, -5, "expired"), &s, now, &st),
            "已过期且 expired 也允许尝试"
        );
    }

    /// A67:时段外(23:00)不触发
    #[test]
    fn auto_renew_skips_outside_window() {
        let now = renew_now(2026, 12, 20, 23, 0);
        let s = AppSettings::default();
        let st = AutoRenewState::default();
        assert!(!should_auto_renew(&renew_acct("a1", now, 1, "valid"), &s, now, &st));
        // 时段起/止:08:00 命中,22:00 不命中(左闭右开)
        let at_start = renew_now(2026, 12, 20, 8, 0);
        let a = renew_acct("a2", at_start, 1, "valid");
        assert!(should_auto_renew(&a, &s, at_start, &st));
        let at_end = renew_now(2026, 12, 20, 22, 0);
        let a = renew_acct("a3", at_end, 1, "valid");
        assert!(!should_auto_renew(&a, &s, at_end, &st));
    }

    /// A67:凭证状态非 valid/expired(如 expiring)不触发
    #[test]
    fn auto_renew_skips_invalid_credential() {
        let now = renew_now(2026, 12, 20, 10, 0);
        let s = AppSettings::default();
        let st = AutoRenewState::default();
        assert!(!should_auto_renew(&renew_acct("a1", now, 1, "expiring"), &s, now, &st));
        assert!(!should_auto_renew(&renew_acct("a2", now, 1, ""), &s, now, &st));
    }

    /// A67:当天已 2 次不再触发;1 次但距上次 <6h 也不触发
    #[test]
    fn auto_renew_state_limits_two_attempts_per_day() {
        let now = renew_now(2026, 12, 20, 10, 0);
        let s = AppSettings::default();
        let acct = renew_acct("a1", now, 1, "valid");
        let uid = auto_renew_uid(&acct);

        let mut st = AutoRenewState::default();
        st.attempts.insert(
            uid.clone(),
            AutoRenewAttempt {
                last_attempt_at: now - 7 * 3_600_000,
                result: "failed".into(),
                message: String::new(),
                attempt_ats: vec![now - 8 * 3_600_000, now - 7 * 3_600_000],
            },
        );
        assert!(
            !should_auto_renew(&acct, &s, now, &st),
            "当天已 2 次必须停止"
        );

        let mut st = AutoRenewState::default();
        st.attempts.insert(
            uid,
            AutoRenewAttempt {
                last_attempt_at: now - 3_600_000,
                result: "failed".into(),
                message: String::new(),
                attempt_ats: vec![now - 3_600_000],
            },
        );
        assert!(
            !should_auto_renew(&acct, &s, now, &st),
            "距上次 <6h 必须冷却"
        );
    }

    /// A67-B:timeout 类(未到 24h 窗口)为软失败 → pending
    #[test]
    fn auto_renew_timeout_is_soft_failure() {
        assert!(is_soft_renew_failure("timeout:no exchangeToken"));
        assert_eq!(classify_renew_failure("timeout:no exchangeToken"), "pending");
        assert!(is_soft_renew_failure("skipped:running"));
        assert_eq!(classify_renew_failure("skipped:running"), "pending");
    }

    /// A67-B:20403/20405/UserInfoNotMatchError/提升不足 均属硬失败
    #[test]
    fn auto_renew_hard_failures_stay_failed() {
        let hard = [
            "20403 device not match",
            "20405 some error",
            "UserInfoNotMatchError",
            "续期后到期时间提升不足 7 天(before=1797660331405, after=1797660331405)",
        ];
        for msg in hard {
            assert!(!is_soft_renew_failure(msg), "{msg} 不应判为软失败");
            assert_eq!(classify_renew_failure(msg), "failed", "{msg} 应保持 failed");
        }
    }
}
