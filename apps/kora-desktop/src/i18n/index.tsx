import {
  createContext,
  useCallback,
  useContext,
  useLayoutEffect,
  useMemo,
  useState,
  type ReactNode,
} from "react";
import { KoraApiError, errorMessage } from "../api/client";
import type { MemoryKind } from "../api/types";

export type Locale = "zh-CN" | "en";
export type AccentPreset = "blue" | "graphite" | "green" | "orange" | "indigo";
export type ThemeMode = "light" | "dark";

export const LOCALE_KEY = "kora-locale";
export const ACCENT_KEY = "kora-accent";
export const ONBOARDING_KEY = "kora-onboarding-done";

export const ACCENT_COLORS: Record<AccentPreset, { light: string; dark: string }> = {
  blue: { light: "#007aff", dark: "#0a84ff" },
  graphite: { light: "#3a3a3c", dark: "#aeaeb2" },
  green: { light: "#248a3d", dark: "#30d158" },
  orange: { light: "#d97706", dark: "#ff9f0a" },
  indigo: { light: "#5856d6", dark: "#5e5ce6" },
};

export const ACCENT_PRESETS: AccentPreset[] = ["blue", "graphite", "green", "orange", "indigo"];

const en = {
  common: {
    browse: "Browse",
    cancel: "Cancel",
    close: "Close",
    copied: "Copied",
    copy: "Copy",
    done: "Done",
    edit: "Edit",
    save: "Save",
    saving: "Saving…",
    saved: "Saved",
    skip: "Skip",
    back: "Back",
    next: "Next",
    finish: "Get Started",
    pin: "Pin",
    unpin: "Unpin",
    delete: "Delete",
    confirmDelete: "Confirm",
    recommended: "Recommended",
    defaultSpace: "General",
    more: "More",
  },
  app: {
    vaultUnreachable: "Unable to reach your local library. Please restart Kora.",
    startingVault: "Opening your library…",
    indexingProgress: "Updating local search index ({completed} / {total})…",
  },
  errors: {
    asrBusy: "Voice engine is busy processing another recording. Try again in a moment.",
    asrLoading: "Voice engine is warming up the model. Please wait a few seconds.",
    asrUnreachable: "Voice engine is offline. Start it or open WhisperFlow to share it.",
    speakerNotFound: "Selected voice profile was not found. Please pick another or enroll again.",
    speakerInvalidName: "Voice profile name supports letters, numbers, hyphens, and underscores (e.g. me or author).",
    switchUnsupported: "The running voice server does not support instant model switching.",
    network: "Could not reach the local service. Please try again.",
  },
  titlebar: {
    minimize: "Minimize",
    maximize: "Maximize",
    restore: "Restore",
    close: "Close",
  },
  sidebar: {
    search: "Search",
    searchAria: "Search notes and memories (Ctrl+K)",
    notes: "Notes",
    notesLabel: "Notes, {count}",
    memories: "Memory",
    memoriesLabel: "Memory, {count}",
    memoriesPendingLabel: "Memory, {count} pending review",
    graph: "Graph",
    voice: "Voice",
    guide: "Guide",
    settings: "Settings",
    spaces: "Spaces",
    addSpace: "New or filter space",
    spacePlaceholder: "Space name",
    allSpaces: "All Spaces",
    lightMode: "Light",
    darkMode: "Dark",
    switchToLight: "Switch to light appearance",
    switchToDark: "Switch to dark appearance",
    asrReachable: "Voice engine ready",
    asrUnreachable: "Voice engine offline",
  },
  notes: {
    filterPlaceholder: "Filter notes",
    newNote: "New Note",
    importFile: "Import File",
    importFolder: "Import Folder",
    importFileAria: "Import Markdown or PDF file",
    dropFile: "Drop Markdown or PDF files here",
    noNotes: "No notes in this space yet.",
    untitled: "Untitled",
    emptyTitle: "Select a note or create a new one",
    emptyHint: "Write in Markdown, clip web pages, or drop files directly into your library.",
    editorMode: "View mode",
    edit: "Write",
    split: "Split",
    preview: "Read",
    extractMemory: "Save as Memory",
    extractMemoryTitle: "Save to Long-Term Memory",
    extractMemoryHint: "Turn a takeaway from this note into a reusable personal memory.",
    extractMemorySaved: "Saved to Memory",
    copyDistill: "Copy AI Summary Prompt",
    noteTitle: "Title",
    noteSpace: "Space",
    addTag: "Add tag",
    addTagPlaceholder: "+ Tag",
    noteBody: "Note body",
    bodyPlaceholder: "Start writing… Use [[Note Title]] to link ideas.",
    unsaved: "Editing…",
    saved: "Saved",
    noWikilink: "No note named “{target}” yet",
    backlinks: "Linked from",
    suggestedLinks: "Suggested links",
    applyLink: "Link {term}",
    voiceEditedHint: "You edited this voice transcript.",
    voiceSyncFeedback: "Help improve voice accuracy",
    voiceSynced: "Correction saved for local voice learning.",
    importFolderTitle: "Import Folder",
    importFolderHint:
      "Markdown, text, and PDF files become searchable right away while semantic indexing finishes quietly in the background.",
    browseFolder: "Choose Folder…",
    folderPath: "Folder path",
    spaceOverride: "Target space (optional)",
    spaceOverridePlaceholder: "Leave blank to group by subfolder",
    imported: "Added",
    skipped: "Unchanged",
    failed: "Skipped",
    import: "Import",
    importing: "Importing…",
    clipUrl: "Clip Web Page",
    clipUrlTitle: "Clip Web Page",
    clipUrlHint: "Save an article or documentation page cleanly into your library.",
    clipUrlField: "Web address",
    clipUrlPlaceholder: "https://",
    clipTitle: "Title (optional)",
    clipTitlePlaceholder: "Use page title automatically",
    clipSpace: "Space",
    clipTags: "Tags",
    clipTagsPlaceholder: "Comma-separated tags",
    clipSubmit: "Clip Page",
    clipping: "Clipping…",
    clipSaved: "Saved “{title}”",
  },
  memories: {
    title: "Memory",
    addMemory: "New Memory",
    addMemorySubmit: "Save Memory",
    previewAi: "AI Preview",
    previewAiTitle: "What Connected AI Assistants See",
    previewAiHint: "Your pinned profile and key preferences stay concise and private on this device.",
    previewAiEmpty: "Pin a few preferences or principles to build your personal AI profile.",
    previewSections: {
      core: "Core Profile & Preferences",
      relevant: "Active Experience",
      general: "Personal Summary",
    },
    showHistory: "History",
    newMemory: "Memory content",
    newMemoryPlaceholder: "Write a preference, principle, or conclusion you want AI assistants to remember…",
    memoryKind: "Category",
    pendingTitle: "Waiting for your review",
    pendingCount: "{count} pending",
    pendingSource: "From",
    conflictHeading: "Replaces an existing memory?",
    conflictCurrent: "Current",
    conflictProposed: "Updated",
    approveSupersede: "Replace Existing",
    approveNew: "Keep as New",
    reject: "Dismiss",
    pinnedSection: "Pinned Profile",
    pinnedEmpty: "Pin key habits or background facts so every AI assistant knows them immediately.",
    activeSection: "Active Memories",
    activeEmpty: "No memories in this space yet.",
    historySection: "Previous Versions",
    historyEmpty: "No replaced memories yet.",
    superseded: "Replaced",
    supersededBy: "View newer version",
    supersede: "Replace",
    replacement: "Write the updated version…",
    supersedeAria: "Replace memory",
    pinnedLabel: "Always on",
    usedCount: "Used {count} times",
    neverUsed: "Ready",
    kinds: {
      profile: "Profile",
      preference: "Preference",
      principle: "Principle",
      conclusion: "Conclusion",
      fact: "Fact",
    },
    sources: {
      human: "Added by you",
      voice: "From voice",
      assistant: "Suggested by AI",
    },
    activitySummary: "{total} local records archived · {pending} waiting to organize",
    activityAllOrganized: "{total} local records archived · all caught up",
    activityEmpty: "Sync recent AI sessions to distill lasting habits automatically",
    activityPrivacy: "Read-only on this device · secrets hidden automatically",
    syncSessions: "Sync Sessions",
    syncingSessions: "Syncing…",
    syncDone: "Added {inserted} new records ({redacted} secrets hidden).",
    syncNone: "Already up to date.",
    askAiOrganize: "Ask AI to Organize",
    organizeCopied: "Prompt copied — paste into your AI assistant",
    organizePrompt:
      "Please organize my recent local sessions in Kora using kora_dream (pull then commit). Strictly classify into profile / preference / principle / conclusion / fact with 1-2 concise standalone sentences each. Skip code snippets, LaTeX/article pastes, tool logs, one-off tasks, and casual chat; mark processed events cleanly and stage only durable takeaways into Memory Inbox for my confirmation.",
    relations: {
      SUPERSEDE: "Updates earlier memory",
      CONTRADICT: "Conflicts with existing",
      COMPLEMENT: "Adds context",
      DUPLICATE: "Similar to existing",
    },
  },
  graph: {
    title: "Knowledge Graph",
    highlightPlaceholder: "Find a topic…",
    zoomOut: "Zoom out",
    zoomIn: "Zoom in",
    resetView: "Reset",
    filters: "Display",
    maxNodes: "Visible nodes",
    minMentions: "Minimum links",
    spacing: "Spacing",
    rebuild: "Refresh Graph",
    rebuilding: "Refreshing…",
    openNote: "Open Note",
    aria: "Knowledge graph",
    empty: "Add a few notes with tags or [[links]] to see your graph take shape.",
    mentions: "{kind} · {count} mentions",
    connected: "Related Topics",
    noNeighbors: "No related topics yet.",
    notes: "Notes",
    noNotes: "No linked notes.",
    memories: "Memories",
    noMemories: "No linked memories.",
    kinds: {
      note: "Note",
      wikilink: "Link",
      tag: "Tag",
      cjk: "Topic",
      term: "Term",
    },
    allSpacesTruncated: "Showing the top {max} connections — pick a space in the sidebar for a focused view.",
  },
  voice: {
    title: "Voice",
    captureMode: "Mode",
    liveStream: "Record",
    batchUpload: "Audio File",
    sharedBadge: "Shared with WhisperFlow",
    localBadge: "Local Engine",
    offlineBadge: "Offline",
    switching: "Switching…",
    tierPro: "v6 Pro",
    tierFast: "v5 Fast",
    space: "Space",
    speaker: "Voice profile",
    speakerNone: "Anyone (no filter)",
    enrollSpeaker: "New Profile…",
    enrollTitle: "Create Voice Profile",
    enrollHint: "Record 3–5 seconds of your voice in a quiet spot so Kora can filter out background speakers.",
    enrollName: "Profile name",
    enrollNamePlaceholder: "e.g. me or author (letters, digits, _ -)",
    enrollNameInvalid: "Please use letters, digits, hyphens, or underscores (e.g. me or author).",
    enrollRecord: "Record Sample",
    enrollStop: "Stop & Save",
    enrollSaved: "Voice profile “{name}” is ready.",
    denoise: "Noise reduction",
    denoiseNone: "Off",
    denoiseSpectral: "Spectral (recommended for voice filter)",
    glossarySummary: "{count} domain terms loaded",
    glossaryShow: "Show",
    glossaryHide: "Hide",
    glossaryEmpty: "No domain terms in this space yet.",
    stopRecording: "Stop & Transcribe",
    recordMic: "Start Recording",
    transcribing: "Transcribing…",
    recordingElapsed: "Recording {time} · press Stop to transcribe cleanly",
    readyHint: "Press Start Recording to dictate offline with your domain terms and voice profile.",
    uploadAudio: "Choose Audio File",
    uploadAudioAria: "Upload audio file",
    dropAudio: "Drop a .wav, .m4a, .mp3, or .flac recording here",
    liveTranscript: "Live Transcript",
    listening: "Listening…",
    liveHint: "Press Start Recording to dictate directly into your library.",
    transcript: "Transcript",
    openSaved: "Open Note",
    saveAsNote: "Save to Notes",
    sendCorrection: "Save Correction",
    savedNote: "Saved to your notes.",
    correctionSent: "Saved — your local voice model will learn from this edit.",
    speakerStats: "Kept {kept} segments · filtered {rejected} background segments",
    noAudio: "No audio was captured.",
    micUnavailable: "Microphone access is not available.",
    connecting: "Connecting…",
    connected: "Ready",
    checking: "Checking…",
    offline: "Offline",
    openSettings: "Voice Settings",
  },
  spotlight: {
    aria: "Quick Search",
    query: "Search",
    placeholder: "Search notes, memories, or actions…",
    hint: "Type to search your notes and memories, or pick a quick action below.",
    noMatches: "No matching notes or memories.",
    notes: "Notes",
    memories: "Memory",
    actions: "Quick Actions",
    actionNewNote: "New Note",
    actionNewMemory: "New Memory",
    actionVoice: "Open Voice",
    actionGuide: "Open Guide",
    navigate: "↑↓ Move",
    openClose: "Enter Open · Esc Close",
    results: "Results",
  },
  guide: {
    dialog: "Kora Guide",
    title: "Welcome to Kora",
    subtitle: "Your private knowledge library and shared memory across every AI assistant.",
    tabs: {
      overview: "Overview",
      import: "Import",
      connect: "AI Assistants",
      voice: "Voice",
    },
    overviewTitle: "Three quiet layers that work together",
    cardNotesTitle: "Notes & Library",
    cardNotesBody:
      "Keep papers, articles, markdown notes, and PDFs in one local folder. AI assistants search only what they need.",
    cardMemoryTitle: "Curated Memory",
    cardMemoryBody:
      "Distill lasting habits, principles, and conclusions. Local protection catches conflicts and keeps suggestions waiting for your approval.",
    cardVoiceTitle: "Local Voice",
    cardVoiceBody:
      "Dictate ideas or drop meeting audio offline. Your notes automatically boost recognition of your technical terms.",
    importTitle: "Bring in your existing notes",
    importBody: "Choose any folder of Markdown or PDF files. Subfolders automatically become spaces.",
    importAction: "Import Folder",
    importedOk: "Added {count} notes to your library.",
    chooseFolder: "Choose Folder",
    connectTitle: "Connect your AI assistants in one click",
    connectBody:
      "Kora configures the connection and installs the latest usage skill automatically—no manual JSON editing needed.",
    connectDone: "Connected & ready (reload your assistant once).",
    connecting: "Connecting…",
    connectSummaryConnected: "{count} connected",
    connectSummaryDetected: "{count} detected",
    connectSummaryNotFound: "{count} not installed",
    copyManual: "Copy Manual Config",
    voiceTitle: "Seamless local voice with WhisperFlow",
    voiceBody:
      "If WhisperFlow is already running, Kora shares the same voice engine automatically with zero extra GPU memory.",
    voiceStart: "Start Local Voice Engine",
    voiceSharedOk: "Connected to the running local voice engine.",
    voiceStartedOk: "Local voice engine started.",
  },
  settings: {
    title: "Settings",
    groups: {
      appearance: "Appearance & Language",
      agents: "AI Assistants",
      voice: "Local Voice Engine",
      capture: "Session Capture & Privacy",
      library: "Library & Maintenance",
      about: "About",
    },
    language: "Language",
    theme: "Appearance",
    light: "Light",
    dark: "Dark",
    accent: "Accent Color",
    chinese: "简体中文",
    english: "English",
    reopenGuide: "Open Welcome Guide",
    agentsHint: "Connect any MCP-compatible AI assistant to your local library and memory.",
    agentConnected: "Connected",
    agentDetected: "Detected",
    agentNotFound: "Not installed",
    agentConnect: "Connect",
    agentResync: "Re-sync",
    agentDisconnect: "Disconnect",
    agentSkillSynced: "Skill synced",
    agentSkillOutdated: "Skill update",
    agentSyncSkills: "Sync Connected Skills",
    agentSyncSkillsDone: "Updated Kora skill for {count} connected assistants.",
    agentSyncSkillsCurrent: "All connected assistants already have the latest skill.",
    agentSpaceWarning: "Register PATH recommended",
    postConnectHints: {
      workbuddy_trust: "Trust & enable Kora in WorkBuddy's MCP panel, then restart your session.",
      codex_reload: "Written to Codex config. Open a new Codex session to activate.",
      opencode_reload: "Written to OpenCode config. Restart OpenCode to activate.",
    },
    manualFormats: {
      standard: "Standard JSON",
      codex: "Codex (TOML)",
      opencode: "OpenCode",
    },
    registerPath: "Add Kora CLI to PATH",
    pathAdded: "Added to PATH. Open a new terminal to use it.",
    pathAlready: "Already on PATH.",
    connectOk: "Connected {name} and updated its Kora skill. Reload {name} once to activate.",
    disconnectOk: "Disconnected {name}.",
    manualConfig: "Manual configuration",
    copyConfig: "Copy Config",
    desktopOnly: "One-click connection is available inside the Kora desktop app.",
    voiceHint: "Automatically shares a running WhisperFlow voice engine on port 18000, or manages one locally.",
    modeLocal: "Shared / Managed",
    modeExternal: "Custom Address",
    models: "Voice model",
    noModels: "No local voice models found yet.",
    modelFolder: "Choose Model Folder…",
    repoPath: "Engine folder",
    browseRepo: "Browse",
    port: "Port",
    startEngine: "Start / Connect",
    stopEngine: "Stop Engine",
    statusShared: "Sharing running engine",
    statusRunning: "Running locally",
    statusStopped: "Stopped",
    engineLogs: "Show engine logs",
    externalUrl: "Voice server URL",
    saveTest: "Save & Check",
    testOk: "Connected to voice server.",
    testFail: "Could not reach that voice server.",
    notes: "Notes",
    memories: "Memories",
    entities: "Topics",
    edges: "Links",
    embedder: "Local semantic model",
    offlineNeural: "Offline Neural",
    gateEngine: "Local smart gate",
    gateReady: "Active · Offline",
    gateFallback: "Standby · Standard search",
    gateHint: "Filters noise, spots memory conflicts, and guards against untrusted text on-device.",
    captureHint: "Read-only capture from local AI assistants and voice notes. Secrets are removed before saving.",
    captureDetected: "Detected",
    captureNotFound: "Not found",
    captureCounts: "{total} saved · {pending} to organize",
    captureSyncNow: "Sync Local Sessions",
    captureExportVoice: "Export Voice Corrections",
    captureExported: "Exported {count} voice correction pairs.",
    captureNoPairs: "No corrected voice transcripts to export yet.",
    captureRedacted: "{count} secrets hidden automatically",
    rebuild: "Rebuild Graph",
    rebuilding: "Rebuilding…",
    rebuilt: "Updated {notes} notes and {entities} topics.",
    reindex: "Rebuild Search Index",
    reindexing: "Indexing…",
    reindexed: "Indexed {chunks} passages and {memories} memories.",
    koraHome: "Library folder",
    version: "Version",
    diagnostics: "Diagnostics",
    copyDiagnostics: "Copy Sanitized Diagnostics",
    copyingDiagnostics: "Checking…",
    diagnosticsCopiedOk: "Copied sanitized diagnostics report. Everything looks healthy; personal paths and secrets are hidden.",
    diagnosticsCopiedFindings: "Copied sanitized diagnostics report ({count} items noted; personal paths and secrets are hidden).",
    diagnosticsFailed: "Could not generate the diagnostics report right now. Please try again.",
  },
  accent: {
    blue: "Blue",
    graphite: "Graphite",
    green: "Green",
    orange: "Amber",
    indigo: "Indigo",
  },
};

type Dict = typeof en;

const zhCN: Dict = {
  common: {
    browse: "浏览",
    cancel: "取消",
    close: "关闭",
    copied: "已复制",
    copy: "复制",
    done: "完成",
    edit: "编辑",
    save: "保存",
    saving: "保存中…",
    saved: "已保存",
    skip: "跳过",
    back: "上一步",
    next: "下一步",
    finish: "开始使用",
    pin: "钉选",
    unpin: "取消钉选",
    delete: "删除",
    confirmDelete: "确认删除",
    recommended: "推荐",
    defaultSpace: "默认空间",
    more: "更多",
  },
  app: {
    vaultUnreachable: "暂时无法连接本地知识库，请重启 Kora 后重试。",
    startingVault: "正在打开你的知识库…",
    indexingProgress: "正在后台更新语义索引（{completed} / {total}）…",
  },
  errors: {
    asrBusy: "语音引擎正忙，请稍候几秒再试。",
    asrLoading: "语音模型正在加载中，请稍候片刻。",
    asrUnreachable: "本地语音引擎未连接，可先启动引擎或打开 WhisperFlow 共享使用。",
    speakerNotFound: "未找到所选声纹，请重新选择或录制声纹。",
    speakerInvalidName: "声纹名称仅支持英文字母、数字、下划线或短横线（例如 me 或 author）。",
    switchUnsupported: "当前连接的语音服务暂不支持原位切换模型。",
    network: "无法连接本地服务，请稍后重试。",
  },
  titlebar: {
    minimize: "最小化",
    maximize: "最大化",
    restore: "还原",
    close: "关闭",
  },
  sidebar: {
    search: "搜索",
    searchAria: "搜索笔记与记忆（Ctrl+K）",
    notes: "笔记",
    notesLabel: "笔记，共 {count} 篇",
    memories: "记忆",
    memoriesLabel: "记忆，共 {count} 条",
    memoriesPendingLabel: "记忆，{count} 条待确认",
    graph: "图谱",
    voice: "语音",
    guide: "使用引导",
    settings: "设置",
    spaces: "空间",
    addSpace: "新建或切换空间",
    spacePlaceholder: "输入空间名称",
    allSpaces: "全部空间",
    lightMode: "浅色",
    darkMode: "深色",
    switchToLight: "切换为浅色外观",
    switchToDark: "切换为深色外观",
    asrReachable: "语音引擎在线",
    asrUnreachable: "语音引擎未连接",
  },
  notes: {
    filterPlaceholder: "筛选笔记",
    newNote: "新建笔记",
    importFile: "导入文件",
    importFolder: "导入文件夹",
    importFileAria: "导入 Markdown 或 PDF 文件",
    dropFile: "拖入 Markdown 或 PDF 文件",
    noNotes: "当前空间还没有笔记。",
    untitled: "无标题笔记",
    emptyTitle: "选择一篇笔记，或开始记录",
    emptyHint: "支持 Markdown 写作、网页剪藏，或直接拖入文档与论文。",
    editorMode: "视图模式",
    edit: "写作",
    split: "分栏",
    preview: "阅读",
    extractMemory: "摘录为记忆",
    extractMemoryTitle: "沉淀为长期记忆",
    extractMemoryHint: "把这篇笔记里的关键结论或规则收进记忆库，供所有 AI 助手复用。",
    extractMemorySaved: "已存入长期记忆",
    copyDistill: "复制 AI 提炼提示词",
    noteTitle: "标题",
    noteSpace: "空间",
    addTag: "添加标签",
    addTagPlaceholder: "+ 标签",
    noteBody: "正文",
    bodyPlaceholder: "开始记录… 使用 [[笔记标题]] 关联相关想法。",
    unsaved: "编辑中…",
    saved: "已保存",
    noWikilink: "还没有名为「{target}」的笔记",
    backlinks: "被以下笔记引用",
    suggestedLinks: "发现可关联词条",
    applyLink: "关联 {term}",
    voiceEditedHint: "检测到你修正了语音转写正文。",
    voiceSyncFeedback: "同步纠错以优化语音识别",
    voiceSynced: "已记录此次修正，将用于持续优化本机语音识别。",
    importFolderTitle: "导入文件夹",
    importFolderHint: "支持 Markdown、文本与 PDF；导入后即可秒搜，语义向量会在后台静默补齐。",
    browseFolder: "选择文件夹…",
    folderPath: "文件夹路径",
    spaceOverride: "归入空间（可选）",
    spaceOverridePlaceholder: "留空则按子文件夹自动分组",
    imported: "新增",
    skipped: "无变化",
    failed: "跳过",
    import: "开始导入",
    importing: "正在导入…",
    clipUrl: "剪藏网页",
    clipUrlTitle: "剪藏网页",
    clipUrlHint: "把网页文章或技术文档整洁地保存进本地知识库。",
    clipUrlField: "网址",
    clipUrlPlaceholder: "https://",
    clipTitle: "标题（可选）",
    clipTitlePlaceholder: "留空则自动提取网页标题",
    clipSpace: "归入空间",
    clipTags: "标签",
    clipTagsPlaceholder: "多个标签用逗号隔开",
    clipSubmit: "保存网页",
    clipping: "正在抓取…",
    clipSaved: "已保存「{title}」",
  },
  memories: {
    title: "记忆",
    addMemory: "添加记忆",
    addMemorySubmit: "保存记忆",
    previewAi: "预览 AI 视角",
    previewAiTitle: "AI 助手会看到的个人摘要",
    previewAiHint: "这里是你钉选的核心画像与关键习惯，精炼保存在本机，随时供接入的 AI 助手读取。",
    previewAiEmpty: "钉选几条常用习惯或背景信息，AI 助手就会第一时间懂你。",
    previewSections: {
      core: "核心画像与偏好",
      relevant: "近期活跃经验",
      general: "个人摘要",
    },
    showHistory: "历史记录",
    newMemory: "记忆内容",
    newMemoryPlaceholder: "写下一条希望所有 AI 助手记住的偏好、规则或经验结论…",
    memoryKind: "分类",
    pendingTitle: "待你确认的新记忆",
    pendingCount: "{count} 条待确认",
    pendingSource: "来源笔记",
    conflictHeading: "与已有记忆相近，是否替换？",
    conflictCurrent: "原记忆",
    conflictProposed: "新建议",
    approveSupersede: "替换旧记忆",
    approveNew: "保留为新记忆",
    reject: "忽略",
    pinnedSection: "常驻画像",
    pinnedEmpty: "将最重要的身份背景或工作习惯「钉选」在这里，每次对话都会自动生效。",
    activeSection: "领域经验",
    activeEmpty: "当前空间还没有活跃记忆。",
    historySection: "已替换的历史",
    historyEmpty: "暂无历史记录。",
    superseded: "已替换",
    supersededBy: "查看新版本",
    supersede: "替换",
    replacement: "输入更新后的表述…",
    supersedeAria: "替换这条记忆",
    pinnedLabel: "常驻生效",
    usedCount: "已使用 {count} 次",
    neverUsed: "就绪",
    kinds: {
      profile: "个人画像",
      preference: "偏好习惯",
      principle: "核心原则",
      conclusion: "经验结论",
      fact: "关键事实",
    },
    sources: {
      human: "手动添加",
      voice: "语音记录",
      assistant: "来自 AI 助手",
    },
    activitySummary: "已收录 {total} 条本地记录 · {pending} 条待整理",
    activityAllOrganized: "已收录 {total} 条本地记录 · 已全部整理",
    activityEmpty: "可同步本机 AI 会话与语音记录，帮助自动沉淀长期记忆",
    activityPrivacy: "仅本机只读扫描 · 入库前自动隐藏密钥",
    syncSessions: "同步会话",
    syncingSessions: "同步中…",
    syncDone: "本次新增 {inserted} 条记录，已自动隐藏 {redacted} 处密钥。",
    syncNone: "本地会话已是最新，没有新增记录。",
    askAiOrganize: "让 AI 整理",
    organizeCopied: "已复制整理指令，发给你的 AI 助手即可",
    organizePrompt:
      "请调用 Kora 的 kora_dream 工具（先 pull 再 commit）整理我最近的本地会话记录。严格按「个人画像 / 偏好习惯 / 核心原则 / 经验结论 / 关键事实」分类提炼，每条压缩为 1–2 句精炼结论放入记忆收件箱待我确认；务必跳过代码片段、论文/文章大段原文、报错日志、一次性任务和闲聊，并把已扫描的事件标记为已处理。",
    relations: {
      SUPERSEDE: "替代旧记忆",
      CONTRADICT: "存在冲突",
      COMPLEMENT: "补充说明",
      DUPLICATE: "内容相近",
    },
  },
  graph: {
    title: "知识图谱",
    highlightPlaceholder: "定位主题或词条…",
    zoomOut: "缩小",
    zoomIn: "放大",
    resetView: "重置",
    filters: "显示选项",
    maxNodes: "节点数量",
    minMentions: "最少关联",
    spacing: "节点间距",
    rebuild: "刷新图谱",
    rebuilding: "正在整理…",
    openNote: "打开笔记",
    aria: "知识图谱",
    empty: "添加几篇带标签或 [[双链]] 的笔记后，知识网络会自动呈现。",
    mentions: "{kind} · 出现 {count} 次",
    connected: "相关主题",
    noNeighbors: "暂无直接关联。",
    notes: "关联笔记",
    noNotes: "暂无关联笔记。",
    memories: "关联记忆",
    noMemories: "暂无关联记忆。",
    kinds: {
      note: "笔记",
      wikilink: "双链",
      tag: "标签",
      cjk: "主题",
      term: "术语",
    },
    allSpacesTruncated: "当前仅展示关联最紧密的 {max} 个节点，可在左侧边栏选择单个空间查看全貌。",
  },
  voice: {
    title: "语音",
    captureMode: "模式",
    liveStream: "录音口述",
    batchUpload: "导入音频",
    sharedBadge: "与 WhisperFlow 共享",
    localBadge: "本地引擎",
    offlineBadge: "未连接",
    switching: "切换中…",
    tierPro: "v6 高精度",
    tierFast: "v5 极速",
    space: "归入空间",
    speaker: "声纹过滤",
    speakerNone: "不限说话人",
    enrollSpeaker: "录制声纹…",
    enrollTitle: "录制我的声纹",
    enrollHint: "在安静环境朗读 3–5 秒，之后可在嘈杂或多人场景下只保留你的声音。",
    enrollName: "声纹名称",
    enrollNamePlaceholder: "例如：me 或 author（支持英文、数字、下划线）",
    enrollNameInvalid: "声纹名称仅支持英文字母、数字、下划线或短横线（例如 me 或 author）。",
    enrollRecord: "开始录制",
    enrollStop: "停止并保存",
    enrollSaved: "声纹「{name}」已创建完成。",
    denoise: "背景降噪",
    denoiseNone: "关闭",
    denoiseSpectral: "频谱降噪（配合声纹推荐）",
    glossarySummary: "已自动加载 {count} 个当前领域热词",
    glossaryShow: "查看",
    glossaryHide: "收起",
    glossaryEmpty: "当前空间暂无领域词条。",
    stopRecording: "停止并转写",
    recordMic: "开始口述",
    transcribing: "正在转写…",
    recordingElapsed: "正在录音 {time} · 点击「停止并转写」生成精准文本",
    readyHint: "点击「开始口述」，录完后将结合当前领域热词与声纹过滤一次性精准转写。",
    uploadAudio: "选择音频文件",
    uploadAudioAria: "上传音频文件",
    dropAudio: "拖入 .wav、.m4a、.mp3 或 .flac 录音文件",
    liveTranscript: "实时转写",
    listening: "正在聆听…",
    liveHint: "点击「开始口述」，说出的想法会离线实时转为文字。",
    transcript: "转写正文",
    openSaved: "打开笔记",
    saveAsNote: "存入笔记",
    sendCorrection: "同步纠错",
    savedNote: "已保存为语音笔记。",
    correctionSent: "已记录纠错，本机语音模型后续会越用越准。",
    speakerStats: "已保留 {kept} 段本人语音 · 过滤 {rejected} 段旁人干扰",
    noAudio: "未采集到有效音频。",
    micUnavailable: "当前环境无法访问麦克风。",
    connecting: "连接中…",
    connected: "已就绪",
    checking: "检测中…",
    offline: "未连接",
    openSettings: "前往语音设置",
  },
  spotlight: {
    aria: "快速搜索",
    query: "搜索",
    placeholder: "搜索笔记、记忆或快捷操作…",
    hint: "输入关键词搜索本地笔记与记忆，或直接选择下方快捷操作。",
    noMatches: "没有找到相关笔记或记忆。",
    notes: "笔记",
    memories: "记忆",
    actions: "快捷操作",
    actionNewNote: "新建笔记",
    actionNewMemory: "添加记忆",
    actionVoice: "打开语音",
    actionGuide: "打开使用引导",
    navigate: "↑↓ 选择",
    openClose: "Enter 打开 · Esc 关闭",
    results: "搜索结果",
  },
  guide: {
    dialog: "使用引导",
    title: "欢迎使用 Kora",
    subtitle: "你的本地个人知识库与跨 AI 助手长期记忆中枢。",
    tabs: {
      overview: "认识 Kora",
      import: "导入资料",
      connect: "连接 AI 助手",
      voice: "语音协同",
    },
    overviewTitle: "三层协作，清晰而不打扰",
    cardNotesTitle: "笔记与资料库",
    cardNotesBody: "把论文、网页、文档与灵感都收在本地。AI 助手只在需要时精准检索，不会拖慢对话。",
    cardMemoryTitle: "沉淀长期记忆",
    cardMemoryBody: "把日常总结的习惯、方法论和规则沉淀为记忆。本地守护引擎会自动识别冲突与异常内容，所有新建议都先等你确认。",
    cardVoiceTitle: "离线专业语音",
    cardVoiceBody: "随口速记或导入会议录音。你的笔记热词会自动注入语音模型，中英混说专业术语也能准确识别。",
    importTitle: "导入你的第一批资料",
    importBody: "选择本地的 Markdown、Obsidian 或 PDF 文件夹，子目录会自动整理为对应空间。",
    importAction: "开始导入",
    importedOk: "已成功导入 {count} 篇笔记。",
    chooseFolder: "选择文件夹",
    connectTitle: "一键连接你的 AI 助手",
    connectBody: "点击即可自动完成连接配置并同步最新版使用技能，无需手动粘贴配置文件。",
    connectDone: "连接并同步完成，重启或刷新一次 AI 助手即可生效。",
    connecting: "连接中…",
    connectSummaryConnected: "已连接 {count}",
    connectSummaryDetected: "已检测到 {count}",
    connectSummaryNotFound: "未安装 {count}",
    copyManual: "复制手动配置",
    voiceTitle: "与 WhisperFlow 零显存翻倍共享",
    voiceBody: "如果你同时开着 WhisperFlow，Kora 会自动共享同一个本地语音引擎，无需重复占用显存。",
    voiceStart: "启动 / 连接语音引擎",
    voiceSharedOk: "已自动共享正在运行的本地语音引擎。",
    voiceStartedOk: "本地语音引擎已启动。",
  },
  settings: {
    title: "设置",
    groups: {
      appearance: "外观与语言",
      agents: "AI 助手连接",
      voice: "本地语音引擎",
      capture: "本地会话采集与隐私",
      library: "知识库维护",
      about: "关于",
    },
    language: "界面语言",
    theme: "外观模式",
    light: "浅色",
    dark: "深色",
    accent: "主题点缀色",
    chinese: "简体中文",
    english: "English",
    reopenGuide: "重新打开使用引导",
    agentsHint: "一键连接支持 MCP 的 AI 助手，并自动同步 Kora 使用技能。",
    agentConnected: "已连接",
    agentDetected: "已检测到",
    agentNotFound: "未安装",
    agentConnect: "连接",
    agentResync: "重新同步",
    agentDisconnect: "断开",
    agentSkillSynced: "已同步技能",
    agentSkillOutdated: "技能有更新",
    agentSyncSkills: "同步已连接技能",
    agentSyncSkillsDone: "已为 {count} 个已连接助手更新最新版技能。",
    agentSyncSkillsCurrent: "所有已连接助手的技能已是最新版。",
    agentSpaceWarning: "建议添加到 PATH",
    postConnectHints: {
      workbuddy_trust: "请在 WorkBuddy 连接器面板中点击「信任并启用」，然后重启会话。",
      codex_reload: "已写入 Codex 配置，新开 Codex 会话即可生效。",
      opencode_reload: "已写入 OpenCode 配置，重启 OpenCode 即可生效。",
    },
    manualFormats: {
      standard: "标准 JSON",
      codex: "Codex (TOML)",
      opencode: "OpenCode",
    },
    registerPath: "添加到系统 PATH",
    pathAdded: "已添加到用户 PATH，新开终端即可直接生效。",
    pathAlready: "已在用户 PATH 中。",
    connectOk: "已连接 {name} 并同步最新版技能，重载一次 {name} 即可生效。",
    disconnectOk: "已断开 {name}。",
    manualConfig: "查看手动配置",
    copyConfig: "复制配置",
    desktopOnly: "一键自动连接仅在 Kora 桌面版中可用。",
    voiceHint: "默认优先共享 WhisperFlow 正在运行的本地引擎（端口 18000），无运行实例时可由 Kora 按需启动。",
    modeLocal: "自动共享 / 本地托管",
    modeExternal: "自定义服务地址",
    models: "语音模型",
    noModels: "未检测到本地语音模型，可手动选择模型目录或切换自定义地址。",
    modelFolder: "选择模型文件夹…",
    repoPath: "引擎源码目录",
    browseRepo: "浏览",
    port: "端口",
    startEngine: "启动 / 连接",
    stopEngine: "停止引擎",
    statusShared: "正在共享外部运行实例",
    statusRunning: "本地托管运行中",
    statusStopped: "未运行",
    engineLogs: "查看运行日志",
    externalUrl: "语音服务地址",
    saveTest: "保存并检测",
    testOk: "语音服务连接正常。",
    testFail: "暂时无法连接到该语音服务。",
    notes: "笔记",
    memories: "活跃记忆",
    entities: "知识主题",
    edges: "关联连线",
    embedder: "本地语义引擎",
    offlineNeural: "离线神经网络",
    gateEngine: "本地智能决策",
    gateReady: "已就绪 · 离线守护",
    gateFallback: "未启用 · 使用基础检索",
    gateHint: "在本地自动判断检索时机、识别记忆冲突并拦截异常指令，零云端密钥。",
    captureHint: "只读扫描本机 AI 助手与语音历史，入库前自动隐藏密钥，提炼内容需你确认后生效。",
    captureDetected: "已检测到",
    captureNotFound: "未检测到",
    captureCounts: "已收录 {total} 条 · {pending} 条待整理",
    captureSyncNow: "立即同步会话",
    captureExportVoice: "导出语音纠错样本",
    captureExported: "已导出 {count} 条脱敏语音纠错样本。",
    captureNoPairs: "暂时还没有可导出的语音修正记录。",
    captureRedacted: "累计自动隐藏 {count} 处敏感密钥",
    rebuild: "重建知识图谱",
    rebuilding: "重建中…",
    rebuilt: "已重新整理 {notes} 篇笔记与 {entities} 个主题。",
    reindex: "重建语义索引",
    reindexing: "索引中…",
    reindexed: "已完成 {chunks} 个段落与 {memories} 条记忆的语义索引。",
    koraHome: "知识库目录",
    version: "版本",
    diagnostics: "诊断报告",
    copyDiagnostics: "复制脱敏诊断报告",
    copyingDiagnostics: "诊断中…",
    diagnosticsCopiedOk: "已复制脱敏诊断报告，未发现异常，已自动隐藏个人路径与密钥。",
    diagnosticsCopiedFindings: "已复制脱敏诊断报告（发现 {count} 项提醒，已自动隐藏个人路径与密钥）。",
    diagnosticsFailed: "暂时无法生成诊断报告，请稍后重试。",
  },
  accent: {
    blue: "蔚蓝",
    graphite: "石墨",
    green: "翠绿",
    orange: "琥珀",
    indigo: "靛青",
  },
};

const DICTS: Record<Locale, Dict> = {
  "zh-CN": zhCN,
  en,
};

export type TranslateFn = (key: string, vars?: Record<string, string | number>) => string;

interface I18nValue {
  locale: Locale;
  setLocale: (locale: Locale) => void;
  accent: AccentPreset;
  setAccent: (accent: AccentPreset) => void;
  t: TranslateFn;
}

const I18nContext = createContext<I18nValue | null>(null);

export function I18nProvider({
  theme,
  children,
}: {
  theme: ThemeMode;
  children: ReactNode;
}) {
  const [locale, setLocaleState] = useState<Locale>(() => loadLocale());
  const [accent, setAccentState] = useState<AccentPreset>(() => loadAccent());

  useLayoutEffect(() => {
    applyAccent(accent, theme);
  }, [accent, theme]);

  useLayoutEffect(() => {
    document.documentElement.lang = locale;
  }, [locale]);

  const setLocale = useCallback((next: Locale) => {
    setLocaleState(next);
    writeStorage(LOCALE_KEY, next);
  }, []);

  const setAccent = useCallback((next: AccentPreset) => {
    setAccentState(next);
    writeStorage(ACCENT_KEY, next);
  }, []);

  const t = useCallback<TranslateFn>(
    (key, vars) => {
      const template = lookup(DICTS[locale], key) ?? lookup(DICTS.en, key) ?? key;
      if (!vars) return template;
      return template.replace(/\{(\w+)\}/g, (match, name: string) =>
        name in vars ? String(vars[name]) : match,
      );
    },
    [locale],
  );

  const value = useMemo(
    () => ({ locale, setLocale, accent, setAccent, t }),
    [accent, locale, setAccent, setLocale, t],
  );

  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}

export function useI18n(): I18nValue {
  const ctx = useContext(I18nContext);
  if (!ctx) {
    throw new Error("useI18n must be used inside I18nProvider");
  }
  return ctx;
}

export function formatSpaceName(space: string, t: TranslateFn): string {
  const clean = space.trim();
  if (!clean || clean.toLowerCase() === "general") {
    return t("common.defaultSpace");
  }
  return clean;
}

export function formatMemoryKind(kind: MemoryKind | string, t: TranslateFn): string {
  const translated = t(`memories.kinds.${kind}`);
  return translated.startsWith("memories.kinds.") ? kind : translated;
}

export function formatMemorySource(sourceAgent: string, t: TranslateFn): string {
  const norm = sourceAgent.trim().toLowerCase();
  if (!norm || norm === "human" || norm === "user") return t("memories.sources.human");
  if (norm === "voice") return t("memories.sources.voice");
  return t("memories.sources.assistant");
}

export function friendlyError(error: unknown, t: TranslateFn): string {
  if (error instanceof KoraApiError) {
    if (error.code === "asr_busy" || error.status === 429) return t("errors.asrBusy");
    if (error.code === "asr_loading" || error.status === 503) return t("errors.asrLoading");
    if (error.code === "asr_unreachable") return t("errors.asrUnreachable");
    if (error.code === "speaker_not_found") return t("errors.speakerNotFound");
    if (error.code === "speaker_invalid_name") return t("errors.speakerInvalidName");
    if (error.code === "switch_unsupported") return t("errors.switchUnsupported");
    if (error.code === "network") return t("errors.network");
  }
  return errorMessage(error);
}

export function applyAccent(accent: AccentPreset, theme: ThemeMode) {
  const palette = ACCENT_COLORS[accent] ?? ACCENT_COLORS.blue;
  document.documentElement.style.setProperty("--color-accent", palette[theme]);
}

export function loadLocale(): Locale {
  const stored = readStorage(LOCALE_KEY);
  if (stored === "zh-CN" || stored === "en") return stored;
  if (typeof navigator !== "undefined" && navigator.language.toLowerCase().startsWith("zh")) {
    return "zh-CN";
  }
  return "zh-CN";
}

export function loadAccent(): AccentPreset {
  const stored = readStorage(ACCENT_KEY);
  if (stored && stored in ACCENT_COLORS) return stored as AccentPreset;
  return "blue";
}

export function isOnboardingDone(): boolean {
  return readStorage(ONBOARDING_KEY) === "1";
}

export function markOnboardingDone() {
  writeStorage(ONBOARDING_KEY, "1");
}

function lookup(dict: unknown, path: string): string | null {
  let current: unknown = dict;
  for (const part of path.split(".")) {
    if (typeof current !== "object" || current === null || !(part in current)) {
      return null;
    }
    current = (current as Record<string, unknown>)[part];
  }
  return typeof current === "string" ? current : null;
}

function readStorage(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function writeStorage(key: string, value: string) {
  try {
    localStorage.setItem(key, value);
  } catch {
    // Storage may be unavailable in restricted environments.
  }
}
