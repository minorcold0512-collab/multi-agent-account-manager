export type ProviderId = string;
export type AuthState = "unknown" | "authenticated" | "logged_out";
export type ThemeMode = "system" | "light" | "dark";

export interface AccountKey {
  providerId: ProviderId;
  uuid: string;
}

export interface ProviderInfo {
  id: ProviderId;
  name: string;
  shortName: string;
  enabled: boolean;
  statusText: string;
  entryUrl: string;
  homepageUrl: string;
  callbackOrigins: string[];
  verifiedMethods: string[];
}










export interface DirectChatTopic {
  id: string;
  title: string;
  threadUrl?: string | null;
  lastRemoteEventId?: string | null;
  updatedAtMs: number;
  messages: GroupChatMessage[];
}

export interface PromptTemplate {
  id: string;
  shortcut: string;
  title: string;
  content: string;
}


export interface NotificationClickTarget {
  kind: "direct" | "group" | "test" | string;
  providerId: string | null;
  accountUuid: string | null;
  groupId: string | null;
}


















export interface AppSettings {
  minimizeToTray: boolean;
  preventSleep?: boolean;
  globalShortcut: string;
  autoApprove: boolean;
  maxWarmDesktopViews?: number;
  idleReclaimMins?: number;
  silentSyncIntervalMins: number;
  enableProtocolTransport?: boolean;
  uiZoomPercent?: number;
  downloadDirectory?: string;
  replyNotificationEnabled?: boolean;
  replySoundEnabled?: boolean;
  replySoundPreset?: string;
  replySoundVolume?: number;
  replySoundCustomName?: string | null;
  replySoundCustomDataUrl?: string | null;
  notifyOnlyWhenBackground?: boolean;
  aiNoteAccessEnabled?: boolean;
  localDeviceId?: string;
  providerOrder?: string[];
}

export type AppearanceDensity = "comfortable" | "compact";

export interface AppearanceConfig {
  accent: string;
  density: AppearanceDensity;
  glassBlurPx: number;
  reduceMotion: boolean;
  performanceMode: boolean;
}

export interface AiReplyNotificationPayload {
  kind: "direct" | "group" | "alert" | "test";
  title: string;
  body: string;
  providerId: string | null;
  accountUuid: string | null;
  groupId: string | null;
  playSound: boolean;
  showPopup: boolean;
  onlyWhenBackground: boolean;
  windowFocused?: boolean;
}


export interface QuotaDetail {
  planLabel: string;
  planValue: string;
  planSubtext: string | null;
  planUsedPercent: number | null;
  extraLabel: string | null;
  extraValue: string | null;
  extraSubtext: string | null;
  extraUsedPercent: number | null;
}




export interface AccountRecord {
  providerId: ProviderId;
  uuid: string;
  alias: string;
  accountEmail?: string | null;
  createdAtMs: number;
  autoAlias: boolean;
  timezone: string | null;
  avatarUrl: string | null;
  quotaText: string | null;
  quotaPercent: number | null;
  quotaDetail: QuotaDetail | null;
  authState: AuthState;
  cookieExpiresAtMs: number | null;
  cookieSessionOnly: boolean;
  lightweightChat?: boolean;
}

export interface ConflictItem {
  uuid: string;
  providers: ProviderId[];
}

export type GroupReplyStatus =
  | "queued"
  | "sending"
  | "streaming"
  | "waiting_approval"
  | "done"
  | "needs_auth"
  | "error";

export interface GroupSharedSkill {
  id: string;
  name: string;
  description: string;
  content: string;
  enabled: boolean;
}

export interface GroupMemberRole {
  member: AccountKey;
  role: string;
  workNote?: string;
  workNoteUpdatedAtMs?: number;
}




export interface GroupRelayTemplateStep {
  member: AccountKey;
  stagePrompt: string;
  expectedDeliverable: string;
}

export interface GroupRelayTemplate {
  id: string;
  name: string;
  description: string;
  steps: GroupRelayTemplateStep[];
  createdAtMs: number;
  updatedAtMs: number;
}


export type GroupWorkflowMode = "parallel" | "review" | "a2a_relay" | "commander";

export interface GroupThreadBinding {
  member: AccountKey;
  threadUrl: string;
  updatedAtMs: number;
}





export interface GroupMediaAttachment {
  kind: "image" | "video" | "audio" | "document" | "file" | string;
  url: string;
  mimeType?: string | null;
  name?: string | null;
  localPath?: string | null;
  textPreview?: string | null;
  sizeBytes?: number | null;
  syncBlobSha256?: string | null;
}

export interface CachedMediaPayload {
  filename: string;
  mimeType: string;
  sizeBytes: number;
  dataBase64: string;
  textContent?: string | null;
}

export interface DirectApprovalOption {
  label: string;
  decision: string;
  destructive: boolean;
}

export interface DirectApprovalRequest {
  provider: string;
  approvalId: string;
  conversationId?: string | null;
  dispatchId?: string | null;
  displayHint?: string | null;
  messageRevision?: number | null;
  inputMode?: "password" | "text" | string | null;
  inputPlaceholder?: string | null;
  summary: string;
  options: DirectApprovalOption[];
}

export interface DirectUploadAttachment {
  name: string;
  mimeType: string;
  dataBase64: string;
  size: number;
  localPath?: string;
  extractedText?: string;
}

export interface PickedLocalAttachment {
  name: string;
  mimeType: string;
  size: number;
  isBinary: boolean;
  textContent?: string;
  dataBase64?: string;
  previewDataUrl?: string;
  localPath?: string;
}

export type AiNoteActionKind = "create" | "append" | "replace" | "delete" | "read";

export type AiNoteActionStatus =
  | "executed"
  | "pending_approval"
  | "rejected"
  | "undone"
  | "error";

export interface AiNoteActionRecord {
  id: string;
  kind: AiNoteActionKind;
  status: AiNoteActionStatus;
  noteId?: string | null;
  title: string;
  content?: string;
  tags?: string[];
  pinned?: boolean | null;
  summary?: string | null;
  error?: string | null;
}

export interface GroupChatMessage {
  id: string;
  role: "user" | "assistant" | string;
  sender: AccountKey | null;
  senderName: string;
  content: string;
  createdAtMs: number;
  status: GroupReplyStatus;
  targets: AccountKey[];
  error: string | null;
  stageLabel?: string | null;
  hopDepth?: number;
  autoRoutedChannel?: string | null;
  media?: GroupMediaAttachment[];
  pendingApproval?: DirectApprovalRequest | null;
  noteActions?: AiNoteActionRecord[];
  replyToId?: string | null;
  task?: {
    userMsgId: string;
    kind: "reply" | "a2a_relay" | "commander_plan" | "commander_worker" | "commander_summary";
    submissionUnconfirmed?: boolean;
    awaitDispatch?: boolean;
    hasDispatch?: boolean;
  };
}

export interface GroupChatRecord {
  id: string;
  name: string;
  members: AccountKey[];
  createdAtMs: number;
  messages: GroupChatMessage[];
  sharedContext: string;
  sharedSkills: GroupSharedSkill[];
  memberRoles: GroupMemberRole[];
  workflowMode?: GroupWorkflowMode;
  maxRelayHops?: number;
  commander?: AccountKey | null;
  threadBindings?: GroupThreadBinding[];
  crossMemberContext?: boolean;
  allowRelayReturn?: boolean;
  maxRevisitsPerMember?: number;
  relayTemplates?: GroupRelayTemplate[];
}

export interface NoteRecord {
  id: string;
  title: string;
  content: string;
  tags?: string[];
  pinned: boolean;
  sourceLabel?: string | null;
  createdAtMs: number;
  updatedAtMs: number;
}

export interface DirectChatRecord {
  providerId?: ProviderId | null;
  accountUuid: string;
  threadUrl?: string | null;
  activeTopicId?: string | null;
  activeTopicTitle?: string | null;
  archivedTopics?: DirectChatTopic[];
  messages: GroupChatMessage[];
}


export interface AccountPageError {
  providerId: ProviderId;
  uuid: string;
  message: string;
}

export interface ManagerSnapshot {
  stateVersion?: number;
  platform: string;
  providers: ProviderInfo[];
  accounts: AccountRecord[];
  selectedProviderId: ProviderId;
  activeAccount: AccountKey | null;
  switchingAccount: AccountKey | null;
  warmAccounts: AccountKey[];
  lastCommitted: AccountKey | null;
  pendingCleanup: AccountKey[];
  conflicts: ConflictItem[];
  notice: string | null;
  modalActive: boolean;
  settings: AppSettings;
  globalShortcutActive: boolean;
  globalShortcutError: string | null;
  groupChats: GroupChatRecord[];
  historyStarts?: Record<string, number>;
  activeGroupId: string | null;
  directChats?: DirectChatRecord[];
  accountErrors?: AccountPageError[];
  protocolCaptureEnabled?: boolean;
  promptTemplates?: PromptTemplate[];
  notes?: NoteRecord[];
  localDeviceId?: string;
  localDeviceName?: string;
}

export interface DownloadNoticeEvent {
  id: number;
  filename: string;
  status: "started" | "completed" | "failed";
  error?: string | null;
}

export interface ExportSyncBundleResponse {
  filename: string;
  savedPath: string | null;
  downloadId: number | null;
  bundleJson: string;
  accountCount: number;
  cookieAccountCount: number;
}

export interface SyncImportSummary {
  addedAccounts: number;
  updatedAccounts: number;
  importedCookieAccounts: number;
  skippedCookieAccounts: number;
  mergedGroups: number;
  restoredAppConfig?: boolean;
}

export interface ImportSyncBundleResponse {
  snapshot: ManagerSnapshot;
  summary: SyncImportSummary;
}

export interface LanSyncShareInfo {
  address: string;
  passphrase: string;
  syncUri: string;
  qrSvg: string;
  expiresAtMs: number;
  maxDownloads: number;
  accountCount: number;
  cookieAccountCount: number;
}

export interface ScanQrResult {
  content: string;
  cancelled: boolean;
}

export interface DiagnosticPreview {
  platform: string;
  appVersion: string;
  osInfo: string;
  logLines: number;
  byteSize: number;
  meta: Record<string, unknown>;
  logsPreview: string;
}

export interface DiagnosticExportResult {
  savedLocalPath: string | null;
  logLines: number;
  byteSize: number;
  message: string;
}

