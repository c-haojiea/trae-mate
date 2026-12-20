import { defineStore } from 'pinia'
import { ref, computed } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'

export interface Account {
  id: string
  name: string
  cookie: string
  createdAt: number
  lastCheckinAt?: number
  lastCheckinResult?: 'success' | 'failed' | 'pending'
  lastCheckinMessage?: string
  points?: number
  enabled: boolean
  desktopUserId?: string
  credentialStatus?: 'valid' | 'expiring' | 'expired'
  dataDir?: string
  machineId?: string
  // 令牌到期时间(毫秒时间戳),随凭据持久化,旧账号回读前为 undefined
  expiresAt?: number
  refreshExpiresAt?: number
  // 实例目录是否仍登录(true/false),未绑定目录或读失败为 null/undefined
  instanceLoggedIn?: boolean | null
  // 参考模式新增
  source?: 'desktop' | 'jwt'
  userId?: string
  jwtExpTimestamp?: number
  jwtStatus?: string // ok | warn | expired | unknown
  hasRefreshToken?: boolean
  jwtAutoRefresh?: boolean
  remainingCredits?: number
  creditsExpireAt?: number
  deviceIdMasked?: string
  cooldownType?: string
  cooldownUntil?: number
  cooldownReason?: string
  checkedToday?: boolean
  /** 用途/项目标签(手动维护) */
  tags?: string[]
  /** 账号备注(最长 2000 字) */
  note?: string | null
}

export interface CheckinLog {
  id: string
  accountId: string
  accountName: string
  time: number
  result: 'success' | 'failed'
  message: string
  pointsGained?: number
}

export interface CheckinResult {
  success: boolean
  message: string
  points?: number
}

export interface PointsResult {
  success: boolean
  message: string
  totalPoints?: number
}

export interface CheckinProgressEvent {
  type: string
  index?: number
  total?: number
  user_id?: string
  name?: string
  status?: string // success | fail | already | skip
  message?: string
  code?: number | null
  credits?: number | null
  delta?: number | null
  error_type?: string
  cooldown_until?: number
}

export interface CreditsDailySnapshot {
  date: string
  total: number
  earned: number
  consumed: number
  /** 当日各账号余额(uid -> 余额);旧数据无此字段(=旧算法) */
  per_account?: Record<string, number> | null
  /** 该条 consumed 是否由旧算法(净值绝对值)得出 */
  consumed_legacy?: boolean
  /** 已过期未用额度(旧快照无此字段) */
  expired?: number | null
}

/** 按账号可归属历史累计(仅统计逐日 per_account 齐全的可归属日) */
export interface ConsumedByUidHistory {
  fromDate?: string | null
  toDate?: string | null
  attributableDays: number
  missingDays: number
  total: Record<string, number>
  monthly: Record<string, Record<string, number>>
}

export interface JwtPreview {
  userId?: string
  expHours?: number
  expTimestamp?: number
}

export interface LaunchResult {
  dataDir: string
  machineId: string
  launched: boolean
}

export interface InstanceState {
  running: boolean
  source: 'none' | 'main' | 'tool'
  isMainAccount: boolean
}

export interface InstanceDirInfo {
  dataDir: string
  userId: string
  accountName: string
  /** token 过期时间(毫秒),0 表示未知 */
  expiresAt: number
  /** 含设备签名密钥(可刷新 token);false 则 token 过期后需重新登录 */
  hasSigningKey: boolean
  running: boolean
  /** 已被应用内账号绑定(同 dataDir 或同 userId) */
  bound: boolean
}

export interface ActivityProject {
  path: string
  lastActive: number
}

/** 「账号活动」页视图记忆的 localStorage key(持久化在组件侧完成) */
export const ACTIVITY_VIEW_KEY = 'traemate.activity.view'

/** 「账号活动」页的账号条目 */
export interface ActivityAccount {
  id: string
  name: string
  enabled: boolean
  tags: string[]
  /** 账号备注(无备注为 null) */
  note?: string | null
  lastOpenedAt: number | null
  openCount30d: number
  projects: ActivityProject[]
  /** 当前余额(remaining_credits.json),无记录为 null */
  balance?: number | null
  /** 令牌到期时间(毫秒),未知为 null */
  expiresAt?: number | null
  /** 桌面凭证状态 */
  credentialStatus?: string | null
}

/** 时间线事件(按 at 倒序) */
export interface ActivityTimelineEvent {
  accountId: string
  name: string
  tags: string[]
  at: number
  entry: string
  /** 该次打开的一句话记录(无则 null) */
  note?: string | null
  /** 关闭实例时自动记录的最近活跃工作区路径(无则 null) */
  autoProject?: string | null
}

export interface ActivityPayload {
  accounts: ActivityAccount[]
  events: ActivityTimelineEvent[]
  usageByAccount?: ActivityUsageAccount[]
  usageDaily?: ActivityUsageDay[]
  projectIndex?: ActivityProjectIndex[]
  generatedAt: string
}

/** 已关闭会话(时长统计口径:closedAt - at,>24h 截断并标 suspicious) */
export interface ActivityUsageSession {
  at: number
  closedAt: number
  durationMs: number
  suspicious: boolean
}

export interface ActivityUsageAccount {
  accountId: string
  name: string
  totalMs: number
  sessionCount: number
  sessions: ActivityUsageSession[]
}

export interface ActivityUsageDay {
  date: string
  openCount: number
  closedCount: number
  totalMs: number
}

/** 项目反向索引(各账号最近项目合并去重) */
export interface ActivityProjectIndex {
  path: string
  name: string
  accountIds: string[]
  lastActive: number
}

/** UI 偏好(后端 ui_state.json):视图记忆与主题记忆 */
export interface UiState {
  activityView?: string | null
  theme?: string | null
}

export interface AppSettings {
  autoCheckin: boolean
  checkinTime: string
  retryCount: number
  retryDelay: number
  /** 自动签到(定时)时账号间执行间隔(分钟),最短 3 */
  autoCheckinIntervalMin?: number
  notifyOnSuccess: boolean
  notifyOnFailed: boolean
  launchAtLogin: boolean
  /** 每日自动积分快照:到点自动刷新余额并重写当日快照 */
  creditsSnapshotEnabled: boolean
  /** 自动快照时间 "HH:mm" */
  creditsSnapshotTime: string
  /** A67:到期自动续期开关 */
  autoRenewEnabled?: boolean
  /** 触发阈值(小时) */
  autoRenewThresholdHours?: number
  /** 允许时段起 "HH:mm" */
  autoRenewStart?: string
  /** 允许时段止 "HH:mm" */
  autoRenewEnd?: string
  // 以下字段为兼容旧 UI(已隐藏),desktop 模式下后端不再使用
  checkinMode?: 'webview' | 'api'
  apiConfig?: {
    checkinUrl: string
    method: 'GET' | 'POST'
    headers: Record<string, string>
    body?: Record<string, any>
  }
}

export const useAppStore = defineStore('app', () => {
  // 状态
  const accounts = ref<Account[]>([])
  const logs = ref<CheckinLog[]>([])
  const settings = ref<AppSettings | null>(null)
  const loading = ref(false)
  const checkingIn = ref(false)
  const launching = ref(false) // 多开启动中
  const waitingLogin = ref(false) // 等待新实例登录导入(打开新实例登录后置 true,login-imported 事件后置 false)
  const instanceRefreshTick = ref(0) // 多开状态刷新信号:自增触发各卡片重查
  // 批量实例状态缓存(一次 IPC 取全部账号,避免每卡片各扫一次进程)
  const instanceStates = ref<Record<string, InstanceState>>({})
  let batchInflight: Promise<Record<string, InstanceState>> | null = null
  const nextRunTime = ref<string | null>(null)
  const checkinProgress = ref<Record<string, CheckinProgressEvent>>({}) // 一键签到实时进度(按 user_id 索引)
  const checkinTotal = ref(0)
  const creditsDaily = ref<CreditsDailySnapshot[]>([])
  // remaining_credits.json 的 updated_at(数据截至时间)
  const creditsUpdatedAt = ref<string | null>(null)
  // 今日逐账号消耗(uid -> 消耗),与看板「今日消耗」同口径
  const consumedByUidToday = ref<Record<string, number>>({})
  const consumedByUidDate = ref<string | null>(null)
  // 按账号可归属历史累计
  const consumedByUidHistory = ref<ConsumedByUidHistory | null>(null)
  // 「账号活动」页数据(打开事件聚合 + 最近项目)
  const activityAccounts = ref<ActivityAccount[]>([])
  const activityEvents = ref<ActivityTimelineEvent[]>([])
  const activityGeneratedAt = ref<string | null>(null)
  // UI 偏好(后端持久化,解决 localStorage 跨进程不保留)
  const uiState = ref<UiState>({})
  // 活动统计(A61):已关闭会话时长 / 日活跃 / 项目索引
  const usageByAccount = ref<ActivityUsageAccount[]>([])
  const usageDaily = ref<ActivityUsageDay[]>([])
  const projectIndex = ref<ActivityProjectIndex[]>([])
  // A67:自动续期状态(uid -> 最近一次尝试)
  const autoRenewStatus = ref<Record<string, { result: 'success' | 'failed' | 'pending' | 'skipped'; message: string; lastAttemptAt: number }>>({})

  // 计算属性
  const enabledAccounts = computed(() => accounts.value.filter(a => a.enabled))
  const todayCheckedCount = computed(() => {
    // 优先参考模式的 checkedToday,回退旧 lastCheckinAt 判断
    const checked = accounts.value.filter(a => a.checkedToday === true).length
    if (checked > 0) return checked
    const today = new Date().toDateString()
    return accounts.value.filter(a => {
      if (!a.lastCheckinAt) return false
      return new Date(a.lastCheckinAt).toDateString() === today && a.lastCheckinResult === 'success'
    }).length
  })
  const progressDone = computed(() => Object.keys(checkinProgress.value).length)

  // 方法
  async function fetchAccounts() {
    try {
      const result = await invoke<Account[]>('get_accounts')
      accounts.value = result || []
      // 账号集合变化时同步刷新批量实例状态缓存(不阻塞列表渲染)
      void fetchAllInstanceStates()
      void fetchAutoRenewStatus()
    } catch (e) {
      console.error('获取账号列表失败:', e)
    }
  }

  async function importDesktopAccount() {
    const result = await invoke('import_desktop_account')
    await fetchAccounts()
    return result
  }

  async function updateAccount(id: string, updates: Partial<Account>) {
    try {
      const result = await invoke('update_account', { id, updates })
      await fetchAccounts()
      return result
    } catch (e) {
      console.error('更新账号失败:', e)
      throw e
    }
  }

  async function deleteAccount(id: string) {
    try {
      await invoke('delete_account', { id })
      await fetchAccounts()
    } catch (e) {
      console.error('删除账号失败:', e)
      throw e
    }
  }

  // 在途签到的账号 id(防连点重复请求触发服务端限频)
  const checkingIds = new Set<string>()

  async function checkinAccount(id: string) {
    if (checkingIds.has(id)) {
      return { success: false, message: '该账号签到进行中，请稍候' } as CheckinResult
    }
    // 一键签到进行中不接受单账号签到,避免并发请求触发限频
    if (checkingIn.value) {
      return { success: false, message: '一键签到进行中，请稍候' } as CheckinResult
    }
    checkingIds.add(id)
    try {
      checkingIn.value = true
      const result = await invoke<CheckinResult>('checkin_account', { id })
      await fetchAccounts()
      await fetchLogs()
      await fetchCreditsDaily()
      return result
    } catch (e) {
      // 失败也重拉一次,保证卡片与看板跟实际一致
      await fetchAccounts()
      await fetchCreditsDaily()
      throw e
    } finally {
      checkingIn.value = false
      checkingIds.delete(id)
    }
  }

  async function checkinAll() {
    try {
      checkingIn.value = true
      const result = await invoke<Array<[Account, CheckinResult]>>('checkin_all')
      await fetchAccounts()
      await fetchLogs()
      await fetchCreditsDaily()
      return result
    } catch (e) {
      // 失败也重拉一次,保证卡片与看板跟实际一致
      await fetchAccounts()
      await fetchCreditsDaily()
      throw e
    } finally {
      checkingIn.value = false
    }
  }

  async function getAccountPoints(id: string) {
    try {
      const result = await invoke<PointsResult>('get_account_points', { id })
      await fetchAccounts()
      return result
    } catch (e) {
      console.error('获取积分失败:', e)
      throw e
    }
  }

  async function fetchLogs(limit = 100) {
    try {
      const result = await invoke<CheckinLog[]>('get_logs', { limit })
      logs.value = result || []
    } catch (e) {
      console.error('获取日志失败:', e)
    }
  }

  async function clearLogs() {
    try {
      await invoke('clear_logs')
      await fetchLogs()
    } catch (e) {
      console.error('清空日志失败:', e)
      throw e
    }
  }

  async function fetchSettings() {
    try {
      const result = await invoke<AppSettings>('get_settings')
      settings.value = result
    } catch (e) {
      console.error('获取设置失败:', e)
    }
  }

  async function saveSettings(newSettings: Partial<AppSettings>) {
    try {
      const result = await invoke<AppSettings>('save_settings', { settings: newSettings })
      settings.value = result
      await fetchNextRunTime()
      return result
    } catch (e) {
      console.error('保存设置失败:', e)
      throw e
    }
  }

  async function fetchNextRunTime() {
    try {
      const result = await invoke<string | null>('get_next_run_time')
      nextRunTime.value = result
    } catch (e) {
      console.error('获取下次执行时间失败:', e)
    }
  }

  // 多开实例:用账号凭据启动免登录的独立 TRAE 实例
  async function launchMulti(id: string) {
    try {
      launching.value = true
      const result = await invoke<LaunchResult>('launch_account_multi', { id })
      await fetchAccounts()
      return result
    } finally {
      launching.value = false
    }
  }

  // 打开新的空白 TRAE 实例供用户登录(登录后后端自动导入账号并 emit login-imported 事件)
  // waitingLogin 标记等待状态,供界面显示持续提示;login-imported 事件回调中复位
  async function openNewLoginInstance() {
    waitingLogin.value = true
    try {
      await invoke('open_new_login_instance')
    } catch (e) {
      waitingLogin.value = false
      throw e
    }
  }

  // 扫描 %APPDATA% 下已存在的多开/登录临时目录(含登录信息的)
  async function scanInstanceDirs(): Promise<InstanceDirInfo[]> {
    try {
      return await invoke<InstanceDirInfo[]>('scan_instance_dirs')
    } catch (e) {
      console.error('扫描多开目录失败:', e)
      return []
    }
  }

  // 从已有多开目录导入账号(同 userId 已存在则更新凭据并绑定目录)
  async function importAccountFromDir(dataDir: string) {
    const result = await invoke<Account>('import_account_from_dir', { dataDir })
    await fetchAccounts()
    return result
  }

  // 手动刷新账号凭证(实例目录回读 + ExchangeToken 刷新 + 回写)
  async function refreshCredential(id: string) {
    const result = await invoke<Account>('refresh_account_credential', { id })
    await fetchAccounts()
    return result
  }

  // 批量拉取全部账号实例状态(单次 IPC,内部只探测一次主实例)
  // 并发调用共享同一个 in-flight 请求,避免 N 张卡片同时各发一次
  async function fetchAllInstanceStates() {
    if (batchInflight) return batchInflight
    batchInflight = (async () => {
      try {
        const res = await invoke<Record<string, InstanceState>>('get_all_instance_states')
        instanceStates.value = res || {}
        return instanceStates.value
      } catch (e) {
        console.error('批量查询实例状态失败:', e)
        return instanceStates.value
      } finally {
        batchInflight = null
      }
    })()
    return batchInflight
  }

  // 查询账号实例运行状态(含来源:主实例/工具实例/未运行)
  // 纯缓存读:命中直接返回;缓存为空才批量拉一次;后台轮询职责交给集中定时器
  async function getInstanceState(id: string): Promise<InstanceState> {
    if (Object.keys(instanceStates.value).length === 0) {
      await fetchAllInstanceStates()
    }
    if (instanceStates.value[id]) return instanceStates.value[id]
    try {
      return await invoke<InstanceState>('get_account_instance_state', { id })
    } catch (e) {
      console.error('查询实例状态失败:', e)
      return { running: false, source: 'none', isMainAccount: false }
    }
  }

  // 统一实例状态轮询(由账号管理页/实例未登录页在激活时启停,不做全局常驻)
  const pollTimer = ref<number | null>(null)

  function startInstanceStatePolling(intervalMs = 15000) {
    stopInstanceStatePolling()
    pollTimer.value = window.setInterval(() => {
      void fetchAllInstanceStates()
    }, intervalMs)
  }

  function stopInstanceStatePolling() {
    if (pollTimer.value !== null) {
      window.clearInterval(pollTimer.value)
      pollTimer.value = null
    }
  }

  // 刷新所有账号的实例运行状态(关闭实例后状态不自动更新,手动刷新用)
  async function refreshInstances() {
    await fetchAllInstanceStates()
    instanceRefreshTick.value++
  }

  // 聚焦账号多开实例的窗口(提到前台)
  async function focusInstance(id: string) {
    await invoke('focus_account_instance', { id })
  }

  // TRAE 客户端路径
  async function getTraeExePath(): Promise<string | null> {
    try {
      return await invoke<string | null>('get_trae_exe_path')
    } catch (e) {
      console.error('获取 TRAE 路径失败:', e)
      return null
    }
  }

  async function setTraeExePath(path: string) {
    await invoke('set_trae_exe_path', { path })
  }

  async function scanTraeExePath(): Promise<string> {
    return await invoke<string>('scan_trae_exe_path')
  }

  // ===== 参考模式:JWT 账号 / 冷却 / 积分 =====

  // 手动录入 JWT 账号
  async function addJwtAccount(name: string, jwt: string, refreshToken?: string, enabled?: boolean) {
    const result = await invoke('account_add_jwt', { name, jwt, refreshToken, enabled })
    await fetchAccounts()
    return result
  }

  // 解析 JWT 预览(弹窗实时显示 user_id / 剩余小时)
  async function parseJwtPreview(jwt: string): Promise<JwtPreview> {
    return await invoke<JwtPreview>('jwt_parse_preview', { jwt })
  }

  // 手动刷新 jwt 账号(refresh_token -> ExchangeToken)
  async function refreshJwt(userId: string) {
    const result = await invoke('refresh_jwt_account', { userId })
    await fetchAccounts()
    return result
  }

  // 清除单个/全部冷却
  async function clearCooldown(userId: string) {
    await invoke('cooldown_clear', { userId })
    await fetchAccounts()
  }
  async function clearAllCooldowns() {
    await invoke('cooldown_clear_all')
    await fetchAccounts()
  }

  // 实时查询单个/全部账号剩余积分
  async function fetchRemainingCredits(userId: string) {
    const result = await invoke<number>('fetch_remaining_credits', { userId })
    await fetchAccounts()
    return result
  }
  async function refreshAllCredits() {
    const result = await invoke<number>('refresh_all_remaining_credits')
    await fetchAccounts()
    // 合流:设置页只调本方法,必须一并重拉快照,否则看板数字要到手动再刷一次才变
    await fetchCreditsDaily()
    return result
  }

  // 每日积分快照
  async function fetchCreditsDaily() {
    const result = await invoke<{
      snapshots: CreditsDailySnapshot[]
      dataUpdatedAt: string | null
      consumedByUidToday?: Record<string, number> | null
      consumedDate?: string | null
      consumedByUidHistory?: ConsumedByUidHistory | null
    }>('credits_daily_list')
    creditsDaily.value = result?.snapshots || []
    creditsUpdatedAt.value = result?.dataUpdatedAt ?? null
    consumedByUidToday.value = result?.consumedByUidToday || {}
    consumedByUidDate.value = result?.consumedDate ?? null
    consumedByUidHistory.value = result?.consumedByUidHistory || null
    return result
  }

  // 导出 CSV(日汇总 + 明细),返回两个文件绝对路径
  async function exportCreditsCsv() {
    return invoke<string[]>('credits_export_csv')
  }

  // ===== 账号活动(A55) =====

  // 导出账号活动 CSV(流水 + 按账号汇总),返回两个文件的绝对路径
  async function exportActivityCsv(days?: number): Promise<string[]> {
    return await invoke<string[]>('export_activity_csv', { days: days ?? null })
  }

  // 拉取「账号活动」数据(打开事件聚合 + 最近项目 + 时间线 + 统计)
  // days: 统计窗口天数,0 = 全部,不传由后端默认 30
  async function fetchAccountActivity(days?: number) {
    try {
      const res = await invoke<ActivityPayload>('account_activity_list', {
        days: days ?? null,
      })
      activityAccounts.value = res?.accounts || []
      activityEvents.value = res?.events || []
      usageByAccount.value = res?.usageByAccount || []
      usageDaily.value = res?.usageDaily || []
      projectIndex.value = res?.projectIndex || []
      activityGeneratedAt.value = res?.generatedAt ?? null
      return res
    } catch (e) {
      console.error('获取账号活动失败:', e)
      return null
    }
  }

  // 更新账号用途标签(后端会去空白/去重/限长)
  async function updateAccountTags(id: string, tags: string[]) {
    const acc = await invoke<Account>('update_account_tags', { id, tags })
    const idx = accounts.value.findIndex((a) => a.id === id)
    if (idx >= 0) accounts.value[idx] = { ...accounts.value[idx], ...acc }
    const aidx = activityAccounts.value.findIndex((a) => a.id === id)
    if (aidx >= 0) activityAccounts.value[aidx] = { ...activityAccounts.value[aidx], tags: acc.tags || [] }
    activityEvents.value = activityEvents.value.map((e) =>
      e.accountId === id ? { ...e, tags: acc.tags || [] } : e
    )
    return acc
  }

  // 更新账号备注(最长 2000 字;空串 = 清除)
  async function updateAccountNote(id: string, note: string | null) {
    const acc = await invoke<Account>('update_account_note', { id, note })
    const idx = accounts.value.findIndex((a) => a.id === id)
    if (idx >= 0) accounts.value[idx] = { ...accounts.value[idx], ...acc }
    const aidx = activityAccounts.value.findIndex((a) => a.id === id)
    if (aidx >= 0) activityAccounts.value[aidx] = { ...activityAccounts.value[aidx], note: acc.note ?? null }
    return acc
  }

  // 给时间线某条打开事件写备注(最长 500 字;空串 = 清除)
  async function setActivityNote(accountId: string, at: number, note: string | null) {
    await invoke('set_activity_note', { accountId, at, note })
    activityEvents.value = activityEvents.value.map((e) =>
      e.accountId === accountId && e.at === at ? { ...e, note: note ?? null } : e
    )
  }

  // ===== UI 偏好(视图/主题后端持久化) =====
  async function fetchUiState() {
    try {
      const res = await invoke<UiState>('ui_state_get')
      uiState.value = res || {}
      return uiState.value
    } catch (e) {
      console.error('获取 UI 偏好失败:', e)
      return uiState.value
    }
  }

  // 只提交传入的字段;后端只覆盖非空字段
  async function saveUiState(patch: { view?: string; theme?: string }) {
    try {
      await invoke('ui_state_set', {
        view: patch.view ?? null,
        theme: patch.theme ?? null,
      })
      uiState.value = {
        ...uiState.value,
        ...(patch.view ? { activityView: patch.view } : {}),
        ...(patch.theme ? { theme: patch.theme } : {}),
      }
    } catch (e) {
      console.error('保存 UI 偏好失败:', e)
    }
  }

  // A67:读取自动续期状态(轻量读盘)
  async function fetchAutoRenewStatus() {
    try {
      const res = await invoke<{ attempts?: Record<string, any> } | null>('auto_renew_status')
      autoRenewStatus.value = res?.attempts || {}
    } catch (e) {
      console.error('获取自动续期状态失败:', e)
    }
  }

  // 初始化
  async function init() {
    loading.value = true
    try {
      await Promise.all([
        fetchAccounts(),
        fetchLogs(),
        fetchSettings(),
        fetchNextRunTime(),
        fetchCreditsDaily(),
        fetchAutoRenewStatus()
      ])
      // 一键签到实时进度事件
      await listen<CheckinProgressEvent>('checkin-start', (e) => {
        const ev = e.payload
        checkinProgress.value = {}
        checkinTotal.value = ev.total ?? 0
      })
      await listen<CheckinProgressEvent>('checkin-progress', (e) => {
        const ev = e.payload
        if (ev.type === 'account' && ev.user_id) {
          checkinProgress.value = { ...checkinProgress.value, [ev.user_id]: ev }
        }
      })
      await listen<CheckinProgressEvent>('checkin-done', async () => {
        await Promise.all([fetchAccounts(), fetchLogs()])
      })
    } finally {
      loading.value = false
    }
  }

  return {
    // 状态
    accounts,
    logs,
    settings,
    loading,
    checkingIn,
    launching,
    waitingLogin,
    instanceRefreshTick,
    instanceStates,
    nextRunTime,
    checkinProgress,
    checkinTotal,
    creditsDaily,
    creditsUpdatedAt,
    consumedByUidToday,
    consumedByUidDate,
    consumedByUidHistory,
    activityAccounts,
    activityEvents,
    activityGeneratedAt,
    autoRenewStatus,
    uiState,
    usageByAccount,
    usageDaily,
    projectIndex,
    // 计算属性
    enabledAccounts,
    todayCheckedCount,
    progressDone,
    // 方法
    fetchAccounts,
    importDesktopAccount,
    updateAccount,
    deleteAccount,
    checkinAccount,
    checkinAll,
    getAccountPoints,
    fetchLogs,
    clearLogs,
    fetchSettings,
    saveSettings,
    fetchNextRunTime,
    launchMulti,
    openNewLoginInstance,
    scanInstanceDirs,
    importAccountFromDir,
    refreshCredential,
    getInstanceState,
    fetchAllInstanceStates,
    startInstanceStatePolling,
    stopInstanceStatePolling,
    focusInstance,
    refreshInstances,
    fetchAccountActivity,
    exportActivityCsv,
    updateAccountTags,
    updateAccountNote,
    setActivityNote,
    fetchUiState,
    saveUiState,
    getTraeExePath,
    setTraeExePath,
    scanTraeExePath,
    addJwtAccount,
    parseJwtPreview,
    refreshJwt,
    clearCooldown,
    clearAllCooldowns,
    fetchRemainingCredits,
    refreshAllCredits,
    fetchCreditsDaily,
    exportCreditsCsv,
    init
  }
})
