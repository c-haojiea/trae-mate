<template>
  <div class="account-card card" :class="{ disabled: !account.enabled, 'instance-dead': instanceDead }">
    <!-- 卡片头部 -->
    <div class="card-header">
      <div class="account-info">
        <div class="avatar">{{ account.name.charAt(0).toUpperCase() }}</div>
        <div class="account-name-wrap">
          <h3 class="account-name">
            {{ account.name }}
            <span v-if="instanceState.isMainAccount" class="badge-main">主账号</span>
            <span v-if="instanceDead" class="badge-dead">实例未登录</span>
          </h3>
          <span class="badge" :class="statusBadgeClass">
            {{ statusText }}
          </span>
          <!-- A59:账号标签入口(点击打开标签编辑弹窗) -->
          <div class="tag-row" @click.stop="openTagEditor">
            <template v-if="account.tags && account.tags.length">
              <span v-for="t in account.tags" :key="t" class="tag-chip">{{ t }}</span>
            </template>
            <span v-else class="tag-chip add">+ 标签</span>
          </div>
          <!-- A63:账号备注(有则显示前 40 字,无则弱化入口) -->
          <div class="note-row" @click.stop="openNoteEditor">
            <span v-if="account.note" class="note-text" :title="account.note">{{ notePreview }}</span>
            <span v-else class="note-add">＋ 备注</span>
          </div>
          <!-- A67:最近一次自动续期失败提示 -->
          <div v-if="renewFailed" class="renew-failed">自动续期失败 · 需手动处理</div>
        </div>
      </div>
      <div class="switch" :class="{ active: account.enabled }" @click="handleToggle">
      </div>
    </div>

    <!-- 卡片内容 -->
    <div class="card-body">
      <div class="info-row">
        <span class="info-label">上次签到</span>
        <span class="info-value">{{ lastCheckinText }}</span>
      </div>
      <div class="info-row">
        <span class="info-label">总积分</span>
        <span class="info-value points">
          {{ account.points || 0 }} 分
        </span>
      </div>
      <div class="info-row">
        <span class="info-label">录入</span>
        <span class="info-value">{{ formatDate(account.createdAt) }}（第 {{ entryDay }} 天）</span>
      </div>
      <div class="info-row" v-if="account.source !== 'jwt' && account.credentialStatus">
        <span class="info-label">桌面凭证</span>
        <span class="cred-value-wrap">
          <span class="info-value" :class="account.credentialStatus === 'expired' ? 'text-danger' : 'text-success'">
            {{ credentialStatusText }}
          </span>
          <button
            class="btn-refresh-cred"
            title="回读 TRAE 最新凭证(打开 TRAE 让它自行刷新后,点此同步)"
            @click="handleRefreshCred"
            :disabled="refreshingCred"
          >
            <Icon name="arrow-path" :size="11" :class="{ spinning: refreshingCred }" />
          </button>
        </span>
      </div>
      <div class="info-row" v-if="account.expiresAt || instanceDead">
        <span class="info-label">令牌到期</span>
        <span class="info-value" :class="tokenExpireClass">{{ tokenExpireText }}</span>
      </div>
      <div class="info-row" v-if="isJwt">
        <span class="info-label">JWT 状态</span>
        <span class="cred-value-wrap">
          <span class="info-value" :class="jwtStatusClass">{{ jwtStatusText }}</span>
          <button
            v-if="account.hasRefreshToken"
            class="btn-refresh-cred"
            title="用 refresh_token 自动刷新 JWT"
            @click="handleRefreshJwt"
            :disabled="refreshingJwt"
          >
            <Icon name="arrow-path" :size="11" :class="{ spinning: refreshingJwt }" />
          </button>
        </span>
      </div>
      <div class="info-row" v-if="account.cooldownType">
        <span class="info-label">冷却中</span>
        <span class="cred-value-wrap">
          <span class="info-value text-danger">{{ cooldownText }}</span>
          <button class="btn-refresh-cred" title="清除冷却状态" @click="handleClearCooldown">
            <Icon name="x-mark" :size="11" />
          </button>
        </span>
      </div>
    </div>

    <!-- 卡片底部 -->
    <div class="card-footer">
      <button
        v-if="!hideCheckin"
        class="btn btn-sm btn-primary"
        @click="handleCheckin"
        :disabled="checkingIn || store.checkingIn || !account.enabled"
      >
        <span v-if="checkingIn" class="spinner"></span>
        <span>{{ checkingIn ? '签到中' : '立即签到' }}</span>
      </button>
      <template v-if="!isJwt">
        <button
          v-if="instanceState.source === 'none'"
          class="btn btn-sm btn-outline"
          @click="handleLaunchMulti"
          :disabled="launching"
          :title="account.dataDir ? '启动该账号的独立实例' : '首次启动:创建独立实例并启动'"
        >
          <span v-if="launching" class="spinner"></span>
          <span>{{ launching ? '程序正在启动,请稍后' : '启动' }}</span>
        </button>
        <button
          v-else
          class="btn btn-sm btn-outline"
          @click="handleFocus"
          :title="instanceState.source === 'main' ? '该账号在主实例运行,点击聚焦主实例窗口' : '该账号工具实例已运行,点击聚焦其窗口'"
        >
          <span>聚焦</span>
        </button>
      </template>
      <button type="button" class="btn btn-sm btn-outline" @click.stop="startEdit">
        编辑
      </button>
      <button class="btn btn-sm btn-outline danger" @click="handleDelete">
        删除
      </button>
    </div>
  </div>
  <div v-if="editing" class="edit-overlay" @click.self="cancelEdit">
    <div class="edit-dialog">
      <h3>编辑账号名称</h3>
      <input v-model="draftName" class="input" autofocus @keyup.enter="saveEdit" @keyup.esc="cancelEdit" />
      <div class="edit-actions"><button class="btn btn-sm btn-outline" @click="cancelEdit">取消</button><button class="btn btn-sm btn-primary" @click="saveEdit">保存</button></div>
    </div>
  </div>
  <!-- A59:标签编辑弹窗(与账号活动页 act-mask/act-editor 保持同一观感) -->
  <div v-if="tagEditing" class="act-mask" @click.self="closeTagEditor">
    <div class="act-editor">
      <h3>{{ account.name }} · 标签</h3>
      <p class="act-editor-hint">回车或逗号添加，最多 8 个，单个不超过 24 字</p>
      <div class="tag-input-box">
        <span v-for="(t, i) in draftTags" :key="t + i" class="tag-chip">
          {{ t }}
          <button type="button" class="tag-x" title="移除" @click.stop="removeDraftTag(i)">×</button>
        </span>
        <input
          ref="tagInput"
          v-model="tagInputText"
          class="tag-input"
          type="text"
          :disabled="draftTags.length >= TAG_MAX"
          :placeholder="draftTags.length >= TAG_MAX ? '已达上限 8 个' : '输入后回车/逗号添加'"
          @keydown="onTagKeydown"
        />
      </div>
      <div class="act-editor-actions">
        <button class="btn btn-sm btn-outline" @click="closeTagEditor">取消</button>
        <button class="btn btn-sm btn-primary" :disabled="tagSaving" @click="saveTags">保存</button>
      </div>
    </div>
  </div>
  <!-- A63:账号备注编辑弹窗 -->
  <div v-if="noteEditing" class="act-mask" @click.self="closeNoteEditor">
    <div class="act-editor">
      <h3>{{ account.name }} · 备注</h3>
      <textarea
        v-model="noteText"
        class="note-textarea"
        rows="5"
        maxlength="2000"
        placeholder="写下对这个账号的印象、用途或注意事项…"
      ></textarea>
      <p class="act-editor-hint note-count">还可输入 {{ 2000 - noteText.length }} 字</p>
      <div class="act-editor-actions">
        <button class="btn btn-sm btn-outline" @click="closeNoteEditor">取消</button>
        <button class="btn btn-sm btn-primary" :disabled="noteSaving" @click="saveNote">保存</button>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { ref, computed, onMounted, watch, nextTick } from 'vue'
import { useAppStore, type Account, type InstanceState } from '../stores/app'

const props = defineProps<{
  account: Account
  /// 实例未登录页使用:隐藏「立即签到」按钮(其余按钮保留)
  hideCheckin?: boolean
}>()

const emit = defineEmits(['toggle', 'delete', 'edit', 'notify'])
const store = useAppStore()

// A67:最近一次自动续期是否失败(uid 与后端状态文件同口径)
const renewFailed = computed(() => {
  const uid = props.account.desktopUserId || props.account.userId || props.account.id
  return store.autoRenewStatus?.[uid]?.result === 'failed'
})

const checkingIn = ref(false)
const launching = ref(false)
const refreshingCred = ref(false)
const refreshingJwt = ref(false)
const instanceState = ref<InstanceState>({ running: false, source: 'none', isMainAccount: false })

const isJwt = computed(() => props.account.source === 'jwt')

onMounted(async () => {
  const cached = store.instanceStates[props.account.id]
  instanceState.value = cached || (await store.getInstanceState(props.account.id))
})

// 实例状态由页面级集中轮询更新(store.instanceStates),卡片只做订阅
watch(
  () => store.instanceStates[props.account.id],
  (v) => {
    if (v) instanceState.value = v
  },
  { deep: true }
)

// 监听全局刷新信号(顶部"刷新"按钮触发),重新查询本账号实例运行状态(含主/工具来源)
watch(() => store.instanceRefreshTick, async () => {
  instanceState.value = await store.getInstanceState(props.account.id)
})
const editing = ref(false)
const draftName = ref(props.account.name)

const statusText = computed(() => {
  if (!props.account.enabled) return '已停用'
  if (!props.account.lastCheckinAt) return '未签到'

  const today = new Date().toDateString()
  const lastDate = new Date(props.account.lastCheckinAt).toDateString()

  if (lastDate === today) {
    if (props.account.lastCheckinResult === 'success') {
      return instanceDead.value ? '今日已签（已失效）' : '今日已签'
    }
    return '今日失败'
  }
  return '待签到'
})

const statusBadgeClass = computed(() => {
  if (!props.account.enabled) return 'badge-muted'
  if (!props.account.lastCheckinAt) return 'badge-warning'

  const today = new Date().toDateString()
  const lastDate = new Date(props.account.lastCheckinAt).toDateString()

  if (lastDate === today) {
    if (props.account.lastCheckinResult === 'success') {
      return instanceDead.value ? 'badge-muted' : 'badge-success'
    }
    return 'badge-danger'
  }
  return 'badge-info'
})

const lastCheckinText = computed(() => {
  if (!props.account.lastCheckinAt) return '从未签到'
  return formatDateTime(props.account.lastCheckinAt)
})

const credentialStatusText = computed(() => {
  if (props.account.credentialStatus === 'expired') return '凭证已失效，请打开 TRAE 实例刷新'
  if (props.account.credentialStatus === 'expiring') return '凭证即将过期，打开 TRAE 实例续期'
  return '凭证有效'
})

const jwtStatusClass = computed(() => {
  switch (props.account.jwtStatus) {
    case 'ok': return 'text-success'
    case 'warn': return 'text-warning'
    case 'expired': return 'text-danger'
    default: return ''
  }
})

const jwtStatusText = computed(() => {
  const status = props.account.jwtStatus
  if (status === 'expired') return 'JWT 已过期'
  if (status === 'unknown') return 'JWT 未知'
  const h = props.account.jwtExpTimestamp
    ? (props.account.jwtExpTimestamp - Date.now() / 1000) / 3600
    : null
  if (status === 'warn' && h != null) return `JWT ${h.toFixed(1)}h 后过期`
  return 'JWT 有效'
})

const cooldownText = computed(() => {
  const t = props.account.cooldownType
  const until = props.account.cooldownUntil || 0
  const reason = props.account.cooldownReason
  if (until >= 9999999999) return `${t}：永久冷却（需重新登录/刷新凭证）`
  const mins = Math.ceil((until - Date.now() / 1000) / 60)
  return `${t}${reason ? '：' + reason : ''} · 剩余 ${Math.max(mins, 0)} 分钟`
})

function handleToggle() {
  emit('toggle', props.account.id, !props.account.enabled)
}

// 签到由卡片自身执行并等待完成,按钮在整个请求期间保持禁用(防止连点触发服务端限频)
async function handleCheckin() {
  if (checkingIn.value) return
  checkingIn.value = true
  try {
    const result = await store.checkinAccount(props.account.id)
    let msg = result?.message || (result?.success ? '签到成功' : '签到失败')
    if (msg.includes('频繁')) msg += ',请稍候一分钟再试'
    emit('notify', msg, result?.success ? 'success' : 'error')
    if (result?.success) {
      const points = await store.getAccountPoints(props.account.id)
      emit('notify',
        points?.success ? '签到后总积分已更新' : (points?.message || '签到成功，但总积分查询失败'),
        points?.success ? 'success' : 'error')
    }
  } catch (e: any) {
    emit('notify', '签到失败: ' + (e?.message || e), 'error')
  } finally {
    checkingIn.value = false
  }
}

async function handleLaunchMulti() {
  launching.value = true
  try {
    await store.launchMulti(props.account.id)
    instanceState.value = { running: true, source: 'tool', isMainAccount: instanceState.value.isMainAccount }
    // 刷新批量缓存(轮询由页面级定时器负责,卡片不再自挂定时器)
    void store.fetchAllInstanceStates()
    emit('notify', '实例已启动', 'success')
  } catch (e: any) {
    emit('notify', '启动失败: ' + (e?.message || e), 'error')
    // 失败可能因状态过时(如该账号已在主实例运行),强制刷一次缓存再修正显示
    await store.fetchAllInstanceStates()
    instanceState.value = await store.getInstanceState(props.account.id)
  } finally {
    launching.value = false
  }
}

async function handleFocus() {
  try {
    await store.focusInstance(props.account.id)
  } catch (e: any) {
    // 实例可能已被用户在外部关闭:强制刷缓存后回查状态,让按钮自动还原为「启动」
    await store.fetchAllInstanceStates()
    const s = await store.getInstanceState(props.account.id)
    instanceState.value = s
    if (s.source === 'none') {
      emit('notify', '该账号实例已关闭,按钮已还原为「启动」', 'success')
    } else {
      emit('notify', '聚焦失败: ' + (e?.message || e), 'error')
    }
  }
}

function handleDelete() {
  emit('delete', props.account.id)
}

// 回读最新凭证:打开 TRAE 实例让它自行刷新 token,点此同步到应用(应用不主动刷新 token)
async function handleRefreshCred() {
  if (refreshingCred.value) return
  refreshingCred.value = true
  try {
    await store.refreshCredential(props.account.id)
    emit('notify', '已回读 TRAE 最新凭证', 'success')
  } catch (e: any) {
    emit('notify', '回读凭证失败: ' + (e?.message || e), 'error')
  } finally {
    refreshingCred.value = false
  }
}

// 刷新 JWT 账号令牌(refresh_token -> ExchangeToken)
async function handleRefreshJwt() {
  if (refreshingJwt.value || !props.account.userId) return
  refreshingJwt.value = true
  try {
    await store.refreshJwt(props.account.userId)
    emit('notify', 'JWT 已刷新', 'success')
  } catch (e: any) {
    emit('notify', 'JWT 刷新失败: ' + (e?.message || e), 'error')
  } finally {
    refreshingJwt.value = false
  }
}

// 清除冷却状态
async function handleClearCooldown() {
  if (!props.account.userId) return
  try {
    await store.clearCooldown(props.account.userId)
    emit('notify', '冷却已清除', 'success')
  } catch (e: any) {
    emit('notify', '清除冷却失败: ' + (e?.message || e), 'error')
  }
}

function startEdit() { tagEditing.value = false; draftName.value = props.account.name; editing.value = true }
function cancelEdit() { editing.value = false }
function saveEdit() { const name = draftName.value.trim(); if (name && name !== props.account.name) emit('edit', props.account.id, name); editing.value = false }

// ===== A59/A63:标签编辑(胶囊输入,与账号活动页同一交互) =====
const TAG_MAX = 8
const TAG_MAX_LEN = 24
const tagEditing = ref(false)
const draftTags = ref<string[]>([])
const tagInputText = ref('')
const tagSaving = ref(false)
const tagInput = ref<HTMLInputElement | null>(null)

function openTagEditor() {
  editing.value = false
  noteEditing.value = false
  draftTags.value = [...(props.account.tags || [])]
  tagInputText.value = ''
  tagEditing.value = true
  nextTick(() => tagInput.value?.focus())
}

function closeTagEditor() {
  tagEditing.value = false
}

function removeDraftTag(i: number) {
  draftTags.value.splice(i, 1)
}

// 回车/逗号 → 追加胶囊;输入框为空时 Backspace → 删除最后一个
function onTagKeydown(e: KeyboardEvent) {
  if (e.isComposing) return
  if (e.key === 'Enter' || e.key === ',' || e.key === '，') {
    e.preventDefault()
    commitTagInput()
    return
  }
  if (e.key === 'Backspace' && tagInputText.value === '' && draftTags.value.length) {
    e.preventDefault()
    draftTags.value.pop()
  }
}

function commitTagInput() {
  const raw = tagInputText.value.trim()
  tagInputText.value = ''
  if (!raw) return
  for (const part of raw.split(/[,，]/).map((s) => s.trim()).filter(Boolean)) {
    if (draftTags.value.length >= TAG_MAX) {
      emit('notify', `已达上限 ${TAG_MAX} 个`, 'error')
      break
    }
    let t = part
    if (t.length > TAG_MAX_LEN) {
      t = t.slice(0, TAG_MAX_LEN)
      emit('notify', `标签超过 ${TAG_MAX_LEN} 字，已截断`, 'error')
    }
    if (!draftTags.value.includes(t)) draftTags.value.push(t)
  }
}

async function saveTags() {
  if (tagSaving.value) return
  commitTagInput()
  tagSaving.value = true
  try {
    await store.updateAccountTags(props.account.id, [...draftTags.value])
    emit('notify', '标签已保存', 'success')
    tagEditing.value = false
  } catch (e: any) {
    emit('notify', String(e?.message || e || '保存标签失败'), 'error')
  } finally {
    tagSaving.value = false
  }
}

// ===== A63:账号备注 =====
const noteEditing = ref(false)
const noteText = ref('')
const noteSaving = ref(false)

const notePreview = computed(() => {
  const n = props.account.note || ''
  return n.length > 40 ? n.slice(0, 40) + '…' : n
})

function openNoteEditor() {
  editing.value = false
  tagEditing.value = false
  noteText.value = props.account.note || ''
  noteEditing.value = true
}

function closeNoteEditor() {
  noteEditing.value = false
}

async function saveNote() {
  if (noteSaving.value) return
  noteSaving.value = true
  try {
    await store.updateAccountNote(props.account.id, noteText.value.trim() || null)
    emit('notify', '备注已保存', 'success')
    noteEditing.value = false
  } catch (e: any) {
    emit('notify', String(e?.message || e || '保存备注失败'), 'error')
  } finally {
    noteSaving.value = false
  }
}


function formatDate(timestamp: number): string {
  const date = new Date(timestamp)
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, '0')}-${String(date.getDate()).padStart(2, '0')}`
}

function formatDateTimeFull(timestamp: number): string {
  const date = new Date(timestamp)
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, '0')}-${String(date.getDate()).padStart(2, '0')} ${String(date.getHours()).padStart(2, '0')}:${String(date.getMinutes()).padStart(2, '0')}`
}

// 实例是否仍登录:仅 false 才标记,null/undefined 不动(避免误伤未绑定目录的账号)
const instanceDead = computed(() => props.account.instanceLoggedIn === false)

// 录入第 N 天:录入当天算第 1 天
const entryDay = computed(() => Math.floor((Date.now() - props.account.createdAt) / 86400000) + 1)

// 令牌到期:>7 天正常色、3-7 天橙色、<3 天或已过期红色
const tokenExpireText = computed(() => {
  // 实例未登录 = 该令牌已无法续期,直接提示重扫
  if (instanceDead.value) return '令牌已失效，需重扫'
  const exp = props.account.expiresAt
  if (!exp) return ''
  const left = exp - Date.now()
  if (left <= 0) return `${formatDateTimeFull(exp)} 已过期`
  const days = Math.floor(left / 86400000)
  return `${formatDateTimeFull(exp)} 剩余 ${days} 天`
})

const tokenExpireClass = computed(() => {
  if (instanceDead.value) return 'text-danger'
  const exp = props.account.expiresAt
  if (!exp) return ''
  const left = exp - Date.now()
  const days = Math.floor(left / 86400000)
  if (left <= 0 || days < 3) return 'text-danger'
  if (days < 7) return 'text-warning'
  return ''
})

function formatDateTime(timestamp: number): string {
  const date = new Date(timestamp)
  const now = new Date()
  const diff = now.getTime() - date.getTime()

  if (diff < 60000) return '刚刚'
  if (diff < 3600000) return `${Math.floor(diff / 60000)} 分钟前`
  if (diff < 86400000) return `${Math.floor(diff / 3600000)} 小时前`

  return `${date.getMonth() + 1}/${date.getDate()} ${String(date.getHours()).padStart(2, '0')}:${String(date.getMinutes()).padStart(2, '0')}`
}
</script>

<style scoped>
/* 账号卡片 - 玻璃,hover 上浮 */
.account-card {
  padding: 20px;
  transition: box-shadow var(--t-smooth), transform var(--t-smooth), border-color var(--t-smooth);
  background: var(--glass-bg);
  border: 1px solid var(--glass-border);
  border-radius: var(--r-lg);
  box-shadow: var(--shadow-soft-raised);
}

.account-card:hover {
  box-shadow: var(--shadow-md-raised);
  border-color: var(--glass-border-strong);
  transform: translateY(-3px);
}

.account-card.disabled {
  opacity: 0.55;
}

/* 实例未登录:整体置灰 + 左侧红条 */
.account-card.instance-dead {
  opacity: 0.62;
  border-left: 3px solid var(--danger);
}

.badge-dead {
  display: inline-block;
  margin-left: 6px;
  padding: 1px 6px;
  border-radius: var(--r-sm);
  background: rgba(220, 38, 38, 0.16);
  color: var(--danger);
  font-size: 10px;
  font-weight: 700;
  vertical-align: middle;
}

.card-header {
  display: flex;
  justify-content: space-between;
  align-items: flex-start;
  margin-bottom: 16px;
}

.account-info {
  display: flex;
  align-items: center;
  gap: 12px;
  flex: 1;
  min-width: 0;
}

/* 头像 - 渐变强调色 + 白字(品牌标识,小面积) */
.avatar {
  width: 44px;
  height: 44px;
  border-radius: 14px;
  background: var(--accent-grad);
  color: #fff;
  display: flex;
  align-items: center;
  justify-content: center;
  font-size: 18px;
  font-weight: 700;
  font-family: 'Nunito', 'Inter', sans-serif;
  box-shadow: 0 6px 16px rgba(0, 180, 216, 0.30), inset 0 1px 0 rgba(255, 255, 255, 0.35);
  flex-shrink: 0;
}

.account-name-wrap {
  display: flex;
  flex-direction: column;
  gap: 6px;
  min-width: 0;
}

.account-name {
  font-size: 15px;
  font-weight: 700;
  color: var(--text-primary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.badge-main {
  display: inline-block;
  margin-left: 8px;
  padding: 2px 8px;
  font-size: 11px;
  font-weight: 600;
  color: #fff;
  background: var(--accent-grad);
  border-radius: 6px;
  vertical-align: middle;
  box-shadow: 0 2px 8px rgba(0, 180, 216, 0.28);
}

.badge {
  width: fit-content;
  align-self: flex-start;
  white-space: nowrap;
}

/* A59:标签行(点击打开标签编辑) */
.tag-row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 4px;
  min-height: 18px;
  cursor: pointer;
}

.tag-chip {
  display: inline-block;
  padding: 1px 8px;
  border-radius: 999px;
  background: var(--bg-secondary);
  border: 1px solid var(--border-color);
  font-size: 11px;
  color: var(--text-secondary);
  max-width: 120px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.tag-chip.add {
  border-style: dashed;
  opacity: 0.8;
}

.tag-row:hover .tag-chip.add {
  opacity: 1;
  color: var(--accent);
}

/* 卡片内容区 - 纯靠间距与底部按钮区分隔,不用边框线(Neumorphism 无 border) */
.card-body {
  margin-bottom: 18px;
}

.info-row {
  display: flex;
  justify-content: space-between;
  align-items: center;
  padding: 6px 0;
}

.info-label {
  font-size: 13px;
  color: var(--text-secondary);
}

.info-value {
  font-size: 13px;
  color: var(--text-primary);
  font-weight: 600;
  max-width: 180px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.info-value.points {
  color: var(--warning);
  font-weight: 700;
}

/* 桌面凭证行:状态 + 手动刷新小按钮 */
.cred-value-wrap {
  display: flex;
  align-items: center;
  gap: 6px;
}

.btn-refresh-cred {
  width: 20px;
  height: 20px;
  border: none;
  border-radius: 50%;
  cursor: pointer;
  display: flex;
  align-items: center;
  justify-content: center;
  background: var(--surface);
  color: var(--text-muted);
  box-shadow: var(--shadow-soft-raised);
  transition: box-shadow var(--t-press), color var(--t-smooth);
  flex-shrink: 0;
}

.btn-refresh-cred:hover:not(:disabled) {
  color: var(--accent);
}

.btn-refresh-cred:active:not(:disabled) {
  box-shadow: var(--shadow-soft-inset);
}

.btn-refresh-cred:disabled {
  cursor: default;
  color: var(--accent);
}

.spinning {
  animation: cred-spin 0.8s linear infinite;
}

@keyframes cred-spin {
  to {
    transform: rotate(360deg);
  }
}

.text-success {
  color: var(--success);
}

.text-warning {
  color: var(--warning);
}

.text-danger {
  color: var(--danger);
}

.card-footer {
  display: flex;
  gap: 8px;
}

.card-footer .btn {
  flex: 1;
}

/* 危险轮廓按钮 - neu 版 */
.btn-outline.danger {
  color: var(--danger);
}

.btn-outline.danger:hover:not(:disabled) {
  color: var(--danger);
  box-shadow: var(--shadow-soft-raised);
}

.btn-outline.danger:active:not(:disabled) {
  box-shadow: var(--shadow-soft-inset);
}

/* 编辑弹窗 */
.edit-overlay {
  position: fixed;
  inset: 0;
  z-index: 1000;
  display: flex;
  align-items: center;
  justify-content: center;
  background: rgba(15, 23, 42, 0.35);
  backdrop-filter: blur(4px);
  -webkit-backdrop-filter: blur(4px);
}

.edit-dialog {
  width: 360px;
  padding: 22px;
  border-radius: var(--r-lg);
  background: var(--glass-bg-strong);
  border: 1px solid var(--glass-border);
  box-shadow: var(--shadow-bold-raised);
}

.edit-dialog h3 {
  font-size: 16px;
  font-weight: 700;
  color: var(--text-primary);
}

.edit-dialog .input {
  width: 100%;
  box-sizing: border-box;
  margin: 16px 0;
}

.edit-actions {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
}

/* A59:标签弹窗(观感与账号活动页 act-mask/act-editor 一致) */
.act-mask {
  position: fixed;
  inset: 0;
  background: rgba(0, 0, 0, 0.45);
  display: flex;
  align-items: center;
  justify-content: center;
  z-index: 60;
}

.act-editor {
  width: 360px;
  max-width: 90vw;
  border-radius: 12px;
  padding: 16px;
  background: var(--bg-primary, #fff);
  border: 1px solid var(--border-color);
}

.act-editor h3 {
  margin: 0 0 6px;
  font-size: 15px;
  color: var(--text-primary);
}

.act-editor-hint {
  margin: 0 0 10px;
  font-size: 12px;
  color: var(--text-secondary);
}

.act-editor .input {
  width: 100%;
  box-sizing: border-box;
}

.act-editor-actions {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  margin-top: 12px;
}

/* A63:账号备注(卡片内摘要 / 弱化入口) */
.note-row {
  min-height: 16px;
  cursor: pointer;
}

.note-text {
  font-size: 11px;
  color: var(--text-secondary);
  font-style: italic;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  display: block;
  max-width: 220px;
}

.note-add {
  font-size: 11px;
  color: var(--text-muted);
  opacity: 0.75;
}

.note-row:hover .note-add {
  opacity: 1;
  color: var(--accent);
}

/* A67:自动续期失败提示 */
.renew-failed {
  margin-top: 2px;
  font-size: 11px;
  color: #f59e0b;
}

/* A63:标签胶囊输入框 */
.tag-input-box {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px;
  min-height: 38px;
  padding: 6px 8px;
  border: 1px solid var(--border-color);
  border-radius: 8px;
  background: var(--surface, transparent);
  box-sizing: border-box;
}

.tag-input-box .tag-chip {
  display: inline-flex;
  align-items: center;
  gap: 4px;
}

.tag-x {
  border: none;
  background: transparent;
  color: var(--text-secondary);
  cursor: pointer;
  font-size: 12px;
  line-height: 1;
  padding: 0;
}

.tag-x:hover {
  color: var(--danger);
}

.tag-input {
  flex: 1;
  min-width: 120px;
  border: none;
  outline: none;
  background: transparent;
  color: var(--text-primary);
  font-size: 13px;
}

.tag-input:disabled {
  cursor: not-allowed;
}

.tag-input::placeholder {
  color: var(--text-muted);
}

/* A63:备注输入 */
.note-textarea {
  width: 100%;
  box-sizing: border-box;
  margin-top: 8px;
  padding: 8px;
  border: 1px solid var(--border-color);
  border-radius: 8px;
  background: var(--surface, transparent);
  color: var(--text-primary);
  font-family: inherit;
  font-size: 13px;
  resize: vertical;
}

.note-count {
  margin: 6px 0 0;
  text-align: right;
}

@keyframes spin {
  to {
    transform: rotate(360deg);
  }
}
</style>
