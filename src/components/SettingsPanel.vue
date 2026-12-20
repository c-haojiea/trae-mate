<template>
  <div class="settings-panel">
    <div class="settings-section card usage-guide">
      <h3 class="section-title">使用提示</h3>
      <p class="section-desc">
        1. 导入账号：在 TRAE 桌面客户端登录后，用「导入当前桌面账号」或扫描已有实例目录导入<br>
        2. 多开实例：每个账号使用独立 data-dir 启动，凭证已绑定，无需在客户端重复登录<br>
        3. 凭证续期：令牌到期时需先打开该账号的实例完成续期，再点账号卡片上的「刷新凭证」
      </p>
    </div>
    <div class="settings-section card" v-if="store.settings">
      <h3 class="section-title">自动签到</h3>
      <p class="section-desc">配置每日自动签到的时间和行为</p>

      <div class="setting-item">
        <div class="setting-info">
          <span class="setting-label">启用自动签到</span>
          <span class="setting-desc">开启后每天在指定时间自动执行签到</span>
        </div>
        <div
          class="switch"
          :class="{ active: store.settings.autoCheckin }"
          @click="toggleAutoCheckin"
        ></div>
      </div>

      <div class="setting-item">
        <div class="setting-info">
          <span class="setting-label">签到时间</span>
          <span class="setting-desc">每天自动执行签到的时间</span>
        </div>
        <input
          type="time"
          class="input time-input"
          :value="store.settings.checkinTime"
          @change="updateCheckinTime"
          :disabled="!store.settings.autoCheckin"
        />
      </div>

      <div class="setting-item">
        <div class="setting-info">
          <span class="setting-label">账号间隔</span>
          <span class="setting-desc">批量签到时每个账号之间的等待间隔（最短 3 分钟）；10 个账号约需 30 分钟</span>
        </div>
        <select
          class="input select-input"
          :value="store.settings.autoCheckinIntervalMin ?? 15"
          @change="updateCheckinInterval"
          :disabled="!store.settings.autoCheckin"
        >
          <option :value="3">3 分钟</option>
          <option :value="5">5 分钟</option>
          <option :value="10">10 分钟</option>
          <option :value="15">15 分钟</option>
          <option :value="30">30 分钟</option>
        </select>
      </div>

      <div class="setting-item">
        <div class="setting-info">
          <span class="setting-label">失败重试次数</span>
          <span class="setting-desc">单个请求网络异常时的重试次数（间隔 1 秒）；签到业务失败不重试，当天由调度最多再试 3 次</span>
        </div>
        <select
          class="input select-input"
          :value="store.settings.retryCount"
          @change="updateRetryCount"
        >
          <option :value="0">不重试</option>
          <option :value="1">1 次</option>
          <option :value="2">2 次</option>
          <option :value="3">3 次</option>
          <option :value="5">5 次</option>
        </select>
      </div>

      <div class="setting-item">
        <div class="setting-info">
          <span class="setting-label">网络重试间隔</span>
          <span class="setting-desc">固定 1 秒，不可配置</span>
        </div>
        <span class="setting-value">1 秒</span>
      </div>
    </div>

    <div class="settings-section card" v-if="store.settings">
      <h3 class="section-title">开机自启动</h3>
      <p class="section-desc">开机后自动启动并静默到系统托盘,保证自动签到持续运行</p>

      <div class="setting-item">
        <div class="setting-info">
          <span class="setting-label">开机自启动</span>
          <span class="setting-desc">开机时自动启动,隐藏到托盘不弹出窗口；关闭主窗口会退出应用，需要夜间自动快照请最小化而不是关闭</span>
        </div>
        <div
          class="switch"
          :class="{ active: store.settings.launchAtLogin }"
          @click="toggleLaunchAtLogin"
        ></div>
      </div>
    </div>

    <div class="settings-section card" v-if="store.settings">
      <h3 class="section-title">通知设置</h3>
      <p class="section-desc">控制签到结果的桌面通知</p>

      <div class="setting-item">
        <div class="setting-info">
          <span class="setting-label">签到成功通知</span>
          <span class="setting-desc">签到成功时显示桌面通知</span>
        </div>
        <div
          class="switch"
          :class="{ active: store.settings.notifyOnSuccess }"
          @click="toggleNotifySuccess"
        ></div>
      </div>

      <div class="setting-item">
        <div class="setting-info">
          <span class="setting-label">签到失败通知</span>
          <span class="setting-desc">签到失败时显示桌面通知</span>
        </div>
        <div
          class="switch"
          :class="{ active: store.settings.notifyOnFailed }"
          @click="toggleNotifyFailed"
        ></div>
      </div>
    </div>

    <div class="settings-section card" v-if="store.settings">
      <h3 class="section-title">桌面凭证签到</h3>
      <p class="section-desc">凭证失效时先打开该实例完成续期，再点刷新凭证；无需重复导入。</p>

      <div class="tip-box">
        <div class="tip-icon"><Icon name="lock" :size="20" /></div>
        <div class="tip-content">
          <p class="tip-title">多账号与凭证失效</p>
          <p class="tip-desc">凭证失效时先打开该实例完成续期，再点「刷新凭证」；其他账号不受影响。</p>
        </div>
      </div>
    </div>

    <div class="settings-section card">
      <h3 class="section-title">定时任务状态</h3>
      <p class="section-desc">查看当前定时任务的运行状态</p>

      <div class="status-grid">
        <div class="status-item">
          <span class="status-label">自动签到</span>
          <span class="status-value" :class="store.settings?.autoCheckin ? 'active' : 'inactive'">
            {{ store.settings?.autoCheckin ? '运行中' : '已停止' }}
          </span>
        </div>
        <div class="status-item">
          <span class="status-label">下次执行</span>
          <span class="status-value">{{ nextRunText }}</span>
        </div>
        <div class="status-item">
          <span class="status-label">下次自动快照</span>
          <span class="status-value">
            {{ store.settings?.creditsSnapshotEnabled ? store.settings?.creditsSnapshotTime : '未启用' }}
          </span>
        </div>
        <div class="status-item">
          <span class="status-label">启用账号数</span>
          <span class="status-value">{{ store.enabledAccounts.length }} 个</span>
        </div>
      </div>
    </div>

    <div class="settings-section card">
      <h3 class="section-title">签到核心 · 参考模式</h3>
      <p class="section-desc">稳定伪设备 ID + 完整请求头 + 错误冷却状态机</p>

      <div class="setting-item">
        <div class="setting-info">
          <span class="setting-label">刷新所有账号积分</span>
          <span class="setting-desc">实时查询剩余积分与过期时间,并自动解冻冷却中的账号</span>
        </div>
        <button class="btn btn-sm btn-outline" @click="handleRefreshAllCredits" :disabled="creditsBusy">
          <span v-if="creditsBusy" class="spinner"></span>
          <span>{{ creditsBusy ? '刷新中...' : '刷新积分' }}</span>
        </button>
      </div>

      <div class="setting-item">
        <div class="setting-info">
          <span class="setting-label">每日自动快照</span>
          <span class="setting-desc">到点自动刷新余额并重写当日快照，解决跨零点消耗归因；应用需保持运行，关机或退出则不触发</span>
        </div>
        <div
          class="switch"
          :class="{ active: store.settings?.creditsSnapshotEnabled }"
          @click="toggleCreditsSnapshot"
        ></div>
      </div>

      <div class="setting-item">
        <div class="setting-info">
          <span class="setting-label">快照时间</span>
          <span class="setting-desc">每天自动重写当日快照的时间（默认 23:55）</span>
        </div>
        <input
          type="time"
          class="input time-input"
          :value="store.settings?.creditsSnapshotTime"
          @change="updateCreditsSnapshotTime"
          :disabled="!store.settings?.creditsSnapshotEnabled"
        />
      </div>

      <div class="setting-item">
        <div class="setting-info">
          <span class="setting-label">清空所有冷却</span>
          <span class="setting-desc">仅清除可恢复的冷却；SessionDead（令牌已无法续期）不会被清除，需打开实例或重新授权</span>
        </div>
        <button class="btn btn-sm btn-outline danger" @click="handleClearAllCooldowns">
          清空冷却
        </button>
      </div>
    </div>

    <div class="settings-section card">
      <h3 class="section-title">自动续期</h3>
      <p class="section-desc">剩余时间不足阈值时自动启动实例完成续期；会短暂弹出 TRAE 窗口</p>

      <div class="setting-item">
        <div class="setting-info">
          <span class="setting-label">到期自动续期</span>
          <span class="setting-desc">剩余时间不足阈值时自动启动实例完成续期；会短暂弹出 TRAE 窗口</span>
        </div>
        <div
          class="switch"
          :class="{ active: store.settings?.autoRenewEnabled }"
          @click="toggleAutoRenew"
        ></div>
      </div>

      <div class="setting-item">
        <div class="setting-info">
          <span class="setting-label">触发阈值（小时）</span>
          <span class="setting-desc">TRAE 约在剩余 24 小时内启动才续期，留 2 小时余量</span>
        </div>
        <input
          type="number"
          min="6"
          max="72"
          class="input time-input"
          :value="store.settings?.autoRenewThresholdHours ?? 26"
          @change="updateAutoRenewThreshold"
          :disabled="!store.settings?.autoRenewEnabled"
        />
      </div>

      <div class="setting-item">
        <div class="setting-info">
          <span class="setting-label">允许时段</span>
          <span class="setting-desc">仅在此期间巡检并启动实例</span>
        </div>
        <div class="time-range">
          <input
            type="time"
            class="input time-input"
            :value="store.settings?.autoRenewStart ?? '08:00'"
            @change="updateAutoRenewStart"
            :disabled="!store.settings?.autoRenewEnabled"
          />
          <span class="range-sep">-</span>
          <input
            type="time"
            class="input time-input"
            :value="store.settings?.autoRenewEnd ?? '22:00'"
            @change="updateAutoRenewEnd"
            :disabled="!store.settings?.autoRenewEnabled"
          />
        </div>
      </div>

      <p class="setting-desc auto-renew-note">巡检周期：每 4 小时一次</p>
    </div>

    <div class="settings-section card">
      <h3 class="section-title">实例启动 · TRAE 客户端路径</h3>
      <p class="section-desc">自动识别 Trae CN / TRAE SOLO CN 等候选客户端；扫描失败时可手动选择</p>

      <div class="setting-item">
        <div class="setting-info">
          <span class="setting-label">客户端路径</span>
          <span class="setting-desc trae-path">{{ traeExePath || '未设置,启动时将自动扫描' }}</span>
        </div>
      </div>

      <div class="trae-path-actions">
        <button class="btn btn-sm btn-outline" @click="scanTraePath" :disabled="pathBusy !== ''">
          <span v-if="pathBusy === 'scan'" class="spinner"></span>
          <span>{{ pathBusy === 'scan' ? '扫描中' : '自动扫描' }}</span>
        </button>
        <button class="btn btn-sm btn-primary" @click="chooseTraePath" :disabled="pathBusy !== ''">
          <span v-if="pathBusy === 'choose'" class="spinner"></span>
          <span>{{ pathBusy === 'choose' ? '选择中' : '选择文件' }}</span>
        </button>
      </div>

      <div class="tip-box">
        <div class="tip-icon"><Icon name="light-bulb" :size="20" /></div>
        <div class="tip-content">
          <p class="tip-title">启动说明</p>
          <p class="tip-desc">每个账号启动一个独立 TRAE 实例(独立 data-dir),用账号凭证免登录、互不干扰;插件目录共享以节省磁盘。每个实例约占 3-8 GB。</p>
        </div>
      </div>
    </div>

    <div class="settings-section card">
      <h3 class="section-title">关于</h3>
      <p class="section-desc">TraeMate · TRAE 多账号签到与实例管理</p>
      <p class="section-desc">支持多账号凭证管理、自动签到、签到后总积分刷新和账号显示名称编辑。凭证仅保存在本机，用于调用 TRAE 桌面接口。</p>

      <div class="about-info">
        <div class="about-row">
          <span class="about-label">版本</span>
          <span class="about-value">v1.2.0</span>
        </div>
        <div class="about-row">
          <span class="about-label">技术栈</span>
          <span class="about-value">Tauri 2 + Vue 3 + Vite</span>
        </div>
        <div class="about-row">
          <span class="about-label">项目地址</span>
          <a class="about-link" href="#" @click.prevent="openRepo">github.com/luckymiaow/trae-mate</a>
        </div>
        <div class="about-row">
          <span class="about-label">数据存储</span>
          <span class="about-value">本地存储 (JSON, DPAPI 加密凭证)</span>
        </div>
      </div>

      <div class="tip-box">
        <div class="tip-icon"><Icon name="light-bulb" :size="20" /></div>
        <div class="tip-content">
          <p class="tip-title">使用提示</p>
          <p class="tip-desc">
            1. 先在 TRAE 桌面客户端登录账号，再导入当前桌面账号<br>
            2. 凭证失效时在账号卡片中重新导入即可，无需重复配置<br>
            3. 自动签到需要应用保持运行状态
          </p>
        </div>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, ref, onMounted } from 'vue'
import { open } from '@tauri-apps/plugin-dialog'
import { invoke } from '@tauri-apps/api/core'
import { useAppStore } from '../stores/app'
import Icon from './Icon.vue'

const store = useAppStore()
const emit = defineEmits(['notify'])

// 打开项目 GitHub 地址
async function openRepo() {
  try {
    await invoke('open_url', { url: 'https://github.com/luckymiaow/trae-mate' })
  } catch (e: any) {
    emit('notify', '打开链接失败: ' + (e?.message || e), 'error')
  }
}

// 多开实例 TRAE 客户端路径
const traeExePath = ref<string | null>(null)
const pathBusy = ref<'' | 'scan' | 'choose'>('')

// 签到核心操作
const creditsBusy = ref(false)

onMounted(async () => {
  traeExePath.value = await store.getTraeExePath()
})

async function handleRefreshAllCredits() {
  creditsBusy.value = true
  try {
    const n = await store.refreshAllCredits()
    emit('notify', `积分刷新完成（成功 ${n} 个账号）`, 'success')
  } catch (e: any) {
    emit('notify', '积分刷新失败: ' + (e?.message || e), 'error')
  } finally {
    creditsBusy.value = false
  }
}

async function handleClearAllCooldowns() {
  try {
    const n = await store.clearAllCooldowns()
    emit('notify', `已清空 ${n} 个冷却状态`, 'success')
  } catch (e: any) {
    emit('notify', '清空冷却失败: ' + (e?.message || e), 'error')
  }
}

async function scanTraePath() {
  pathBusy.value = 'scan'
  try {
    const path = await store.scanTraeExePath()
    traeExePath.value = path
    emit('notify', '已扫描到 TRAE 路径', 'success')
  } catch (e: any) {
    emit('notify', '扫描失败: ' + (e?.message || e), 'error')
  } finally {
    pathBusy.value = ''
  }
}

async function chooseTraePath() {
  pathBusy.value = 'choose'
  try {
    const selected = await open({
      multiple: false,
      filters: [{ name: 'TRAE SOLO CN', extensions: ['exe'] }]
    })
    if (typeof selected === 'string' && selected) {
      await store.setTraeExePath(selected)
      traeExePath.value = selected
      emit('notify', '路径已保存', 'success')
    }
  } catch (e: any) {
    emit('notify', '选择文件失败: ' + (e?.message || e), 'error')
  } finally {
    pathBusy.value = ''
  }
}

const nextRunText = computed(() => {
  if (!store.settings?.autoCheckin) return '未启用'
  if (!store.nextRunTime) return '计算中...'

  const nextTime = new Date(store.nextRunTime)
  const now = new Date()
  const diff = nextTime.getTime() - now.getTime()

  if (diff <= 0) return '即将执行'

  const hours = Math.floor(diff / 3600000)
  const minutes = Math.floor((diff % 3600000) / 60000)

  if (hours > 0) {
    return `${hours} 小时 ${minutes} 分钟后`
  }
  return `${minutes} 分钟后`
})

async function toggleAutoCheckin() {
  if (!store.settings) return
  await store.saveSettings({ autoCheckin: !store.settings.autoCheckin })
}

async function updateCheckinTime(e: Event) {
  const value = (e.target as HTMLInputElement).value
  await store.saveSettings({ checkinTime: value })
}

async function toggleCreditsSnapshot() {
  if (!store.settings) return
  await store.saveSettings({ creditsSnapshotEnabled: !store.settings.creditsSnapshotEnabled })
}

async function updateCreditsSnapshotTime(e: Event) {
  const value = (e.target as HTMLInputElement).value
  await store.saveSettings({ creditsSnapshotTime: value })
}

// A67:自动续期
async function toggleAutoRenew() {
  if (!store.settings) return
  await store.saveSettings({ autoRenewEnabled: !store.settings.autoRenewEnabled })
}

async function updateAutoRenewThreshold(e: Event) {
  const raw = Number((e.target as HTMLInputElement).value)
  if (!Number.isFinite(raw)) return
  const value = Math.min(72, Math.max(6, Math.round(raw)))
  await store.saveSettings({ autoRenewThresholdHours: value })
}

async function updateAutoRenewStart(e: Event) {
  const value = (e.target as HTMLInputElement).value
  await store.saveSettings({ autoRenewStart: value })
}

async function updateAutoRenewEnd(e: Event) {
  const value = (e.target as HTMLInputElement).value
  await store.saveSettings({ autoRenewEnd: value })
}

async function updateCheckinInterval(e: Event) {
  const value = parseInt((e.target as HTMLSelectElement).value)
  await store.saveSettings({ autoCheckinIntervalMin: value })
}

async function updateRetryCount(e: Event) {
  const value = parseInt((e.target as HTMLSelectElement).value)
  await store.saveSettings({ retryCount: value })
}

async function toggleNotifySuccess() {
  if (!store.settings) return
  await store.saveSettings({ notifyOnSuccess: !store.settings.notifyOnSuccess })
}

async function toggleNotifyFailed() {
  if (!store.settings) return
  await store.saveSettings({ notifyOnFailed: !store.settings.notifyOnFailed })
}

async function toggleLaunchAtLogin() {
  if (!store.settings) return
  await store.saveSettings({ launchAtLogin: !store.settings.launchAtLogin })
}
</script>

<style scoped>
.settings-panel {
  max-width: 720px;
  margin: 0 auto;
}

/* A67:自动续期时段 */
.time-range {
  display: flex;
  align-items: center;
  gap: 6px;
}

.range-sep {
  color: var(--text-secondary);
}

.auto-renew-note {
  margin: 4px 0 0;
}

/* 危险轮廓按钮(清空冷却) */
.btn-outline.danger {
  color: var(--danger);
}

.btn-outline.danger:hover:not(:disabled) {
  color: var(--danger);
  box-shadow: var(--shadow-soft-raised);
}

/* 设置分区卡片 - 玻璃 */
.settings-section {
  padding: 24px;
  margin-bottom: 20px;
  background: var(--glass-bg);
  border: 1px solid var(--glass-border);
  border-radius: var(--r-lg);
  box-shadow: var(--shadow-soft-raised);
}

.section-title {
  font-size: 16px;
  font-weight: 700;
  color: var(--text-primary);
  margin-bottom: 4px;
}

.section-desc {
  font-size: 13px;
  color: var(--text-secondary);
  margin-bottom: 20px;
  line-height: 1.5;
}

.setting-item {
  display: flex;
  justify-content: space-between;
  align-items: center;
  padding: 14px 12px;
  margin-bottom: 8px;
  background: var(--surface);
  border: none;
  border-radius: 10px;
  box-shadow: var(--shadow-soft-inset);
}

.setting-item:last-child {
  margin-bottom: 0;
}

.setting-info {
  flex: 1;
}

.setting-label {
  display: block;
  font-size: 14px;
  font-weight: 600;
  color: var(--text-primary);
  margin-bottom: 4px;
}

.setting-desc {
  font-size: 12px;
  color: var(--text-muted);
}

.time-input {
  width: 120px;
  text-align: center;
}

.select-input {
  width: 140px;
}

/* 模式选择(当前隐藏) */
.mode-options {
  display: flex;
  flex-direction: column;
  gap: 12px;
  margin-bottom: 20px;
}

.mode-option {
  display: flex;
  align-items: center;
  gap: 14px;
  padding: 16px;
  border: none;
  border-radius: var(--r-md);
  cursor: pointer;
  transition: all var(--t-smooth);
  background: var(--surface);
  box-shadow: var(--shadow-soft-raised);
}

.mode-option:hover {
  box-shadow: var(--shadow-md-raised);
}

.mode-option.active {
  box-shadow: var(--shadow-soft-inset);
}

.mode-icon {
  font-size: 28px;
  flex-shrink: 0;
  color: var(--accent);
  display: flex;
  align-items: center;
}

.mode-info {
  flex: 1;
}

.mode-name {
  display: block;
  font-size: 14px;
  font-weight: 700;
  color: var(--text-primary);
  margin-bottom: 4px;
}

.mode-desc {
  font-size: 12px;
  color: var(--text-secondary);
  line-height: 1.5;
}

.mode-radio {
  width: 20px;
  height: 20px;
  border: none;
  border-radius: 50%;
  flex-shrink: 0;
  position: relative;
  background: var(--surface);
  box-shadow: var(--shadow-soft-inset);
}

.mode-radio.checked::after {
  content: '';
  position: absolute;
  top: 50%;
  left: 50%;
  transform: translate(-50%, -50%);
  width: 10px;
  height: 10px;
  background: var(--accent);
  border-radius: 50%;
  box-shadow: var(--accent-glow);
}

/* API 配置(当前隐藏) */
.api-config {
  padding-top: 20px;
  box-shadow: inset 0 2px 4px var(--shadow-light);
}

.form-group {
  margin-bottom: 16px;
}

.form-group:last-child {
  margin-bottom: 0;
}

.form-label {
  display: block;
  font-size: 13px;
  font-weight: 600;
  color: var(--text-primary);
  margin-bottom: 8px;
}

.textarea {
  resize: vertical;
  min-height: 80px;
  font-family: 'SF Mono', Monaco, monospace;
  font-size: 12px;
}

.form-hint {
  font-size: 12px;
  color: var(--text-muted);
  margin-top: 6px;
}

/* 状态网格 - 三个凸起小卡 */
.status-grid {
  display: grid;
  grid-template-columns: repeat(3, 1fr);
  gap: 16px;
}

.status-item {
  text-align: center;
  padding: 16px;
  background: var(--surface);
  border: none;
  border-radius: var(--r-sm);
  box-shadow: var(--shadow-soft-raised);
}

.status-label {
  display: block;
  font-size: 12px;
  color: var(--text-secondary);
  margin-bottom: 8px;
}

.status-value {
  font-family: 'Nunito', 'Inter', sans-serif;
  font-size: 16px;
  font-weight: 700;
  color: var(--text-primary);
}

.status-value.active {
  color: var(--success);
}

.status-value.inactive {
  color: var(--text-muted);
}

/* 关于 */
.about-info {
  margin-bottom: 16px;
}

.about-row {
  display: flex;
  justify-content: space-between;
  padding: 8px 0;
  border: none;
  box-shadow: inset 0 -1px 2px var(--shadow-light);
}

.about-row:last-child {
  box-shadow: none;
}

.about-label {
  font-size: 13px;
  color: var(--text-secondary);
}

.about-value {
  font-size: 13px;
  font-weight: 600;
  color: var(--text-primary);
}

.about-link {
  font-size: 13px;
  font-weight: 600;
  color: var(--accent);
  text-decoration: none;
  cursor: pointer;
}

.about-link:hover {
  text-decoration: underline;
}

/* 提示框 - 凹槽 + 强调色图标/标题 */
.tip-box {
  display: flex;
  gap: 12px;
  padding: 14px;
  background: var(--surface);
  border: none;
  border-radius: var(--r-sm);
  box-shadow: var(--shadow-soft-inset);
  margin-top: 16px;
}

.tip-icon {
  color: var(--accent);
  display: flex;
  align-items: center;
  flex-shrink: 0;
}

.tip-box.warning .tip-icon {
  color: var(--warning);
}

.tip-title {
  font-size: 13px;
  font-weight: 700;
  color: var(--accent);
  margin-bottom: 4px;
}

.tip-box.warning .tip-title {
  color: var(--warning);
}

.tip-desc {
  font-size: 12px;
  color: var(--text-secondary);
  line-height: 1.6;
}

/* 多开路径操作按钮组 */
.trae-path-actions {
  display: flex;
  gap: 10px;
  margin-top: 14px;
}

.trae-path {
  word-break: break-all;
  font-family: 'SF Mono', Monaco, monospace;
  font-size: 12px;
}
</style>
