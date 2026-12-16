import {
  createContext,
  useCallback,
  useContext,
  useLayoutEffect,
  useMemo,
  useState,
  type ReactNode,
} from "react";

export type Locale = "zh-CN" | "en";
export type AccentPreset = "indigo" | "emerald" | "amber" | "rose" | "slate";
export type ThemeMode = "light" | "dark";

export const LOCALE_KEY = "kora-locale";
export const ACCENT_KEY = "kora-accent";
export const ONBOARDING_KEY = "kora-onboarding-done";

export const ACCENT_COLORS: Record<AccentPreset, { light: string; dark: string }> = {
  indigo: { light: "#4f46e5", dark: "#6366f1" },
  emerald: { light: "#059669", dark: "#10b981" },
  amber: { light: "#d97706", dark: "#f59e0b" },
  rose: { light: "#e11d48", dark: "#f43f5e" },
  slate: { light: "#334155", dark: "#94a3b8" },
};

export const ACCENT_PRESETS: AccentPreset[] = ["indigo", "emerald", "amber", "rose", "slate"];

const en = {
  common: {
    browse: "Browse",
    cancel: "Cancel",
    close: "Close",
    copied: "Copied",
    copy: "Copy",
    done: "Done",
    save: "Save",
    skip: "Skip",
    back: "Back",
    next: "Next",
    finish: "Finish",
    local: "Local",
    pin: "Pin",
    unpin: "Unpin",
    delete: "Delete",
    confirmDelete: "Confirm delete",
    recommended: "recommended",
    refresh: "Refresh",
  },
  app: {
    vaultUnreachable: "Local vault is unreachable",
    startingVault: "Starting local vault…",
    indexingProgress: "Upgrading offline neural index in background ({completed} / {total})…",
  },
  sidebar: {
    search: "Search",
    searchAria: "Search, Ctrl+K",
    notes: "All Notes",
    notesLabel: "All Notes, {count}",
    inbox: "Memory Inbox",
    inboxLabel: "Memory Inbox, {count} pending",
    memories: "Memories",
    memoriesLabel: "Memories, {count}",
    graph: "Knowledge Graph",
    voice: "Voice Capture",
    settings: "Settings",
    spaces: "Spaces",
    filterBySpace: "Filter by space",
    spaceFilter: "Space filter",
    filterASpace: "Filter a space",
    allSpaces: "All spaces",
    all: "All",
    lightMode: "Light mode",
    darkMode: "Dark mode",
    switchToLight: "Switch to light mode",
    switchToDark: "Switch to dark mode",
    localVault: "Local vault",
    asrReachable: "Local ASR reachable",
    asrUnreachable: "Local ASR unreachable",
  },
  notes: {
    filterNotes: "Filter notes",
    filterPlaceholder: "Filter",
    newNote: "New Note",
    importFile: "Import File",
    importFolder: "Import Folder",
    importFileAria: "Import MD/PDF file",
    dropFile: "Drop a Markdown or PDF file",
    noNotes: "No notes in this space yet.",
    untitled: "Untitled",
    emptyTitle: "Select a note or create one.",
    emptyHint: "Import Markdown and PDF, or drop a file on the list.",
    editorMode: "Editor mode",
    edit: "Edit",
    split: "Split",
    preview: "Preview",
    copyDistill: "Copy Distill Prompt",
    noteTitle: "Note title",
    noteSpace: "Note space",
    addTag: "Add tag",
    addTagPlaceholder: "Add tag",
    noteBody: "Note body",
    bodyPlaceholder: "Write in Markdown. Link notes with [[wikilinks]].",
    unsaved: "Unsaved",
    saved: "Saved",
    saveHint: "{status} · Ctrl+S",
    noWikilink: "No note matches [[{target}]]",
    importFolderTitle: "Import Folder",
    importFolderHint:
      "Import finishes immediately with full-text search & graph; 512-d offline neural embeddings run silently in the background.",
    browseFolder: "Browse Folder…",
    folderPath: "Folder path",
    spaceOverride: "Space override",
    spaceOverridePlaceholder: "Blank = auto-detect from subfolder names",
    imported: "imported",
    skipped: "skipped_unchanged",
    failed: "failed",
    import: "Import",
    importing: "Importing…",
    clipUrl: "Clip URL",
    clipUrlTitle: "Clip URL",
    clipUrlHint: "Save a web page as a Markdown note in your local vault.",
    clipUrlField: "URL",
    clipUrlPlaceholder: "https://...",
    clipTitle: "Title",
    clipTitlePlaceholder: "Optional custom title",
    clipSpace: "Space",
    clipTags: "Tags",
    clipTagsPlaceholder: "comma-separated tags",
    clipSubmit: "Clip Page",
    clipping: "Clipping…",
    clipSaved: "Clipped {title} · {count} characters",
  },
  inbox: {
    title: "Memory Inbox",
    subtitleBefore: "Agents propose memories with",
    subtitleAfter: ". Nothing enters the active vault until you approve it.",
    loading: "Loading inbox…",
    emptyTitle: "Inbox is clear",
    emptyBefore: "MCP-compatible agents read a note with",
    emptyMid: ", check",
    emptyAfter:
      ", and propose durable principles here. Rejected and pending cards never leak into the briefing.",
    memoryText: "Memory text",
    sources: "Sources",
    conflicts: "Conflict candidates",
    approveSupersede: "Approve & Supersede",
    approveNew: "Approve as New",
    reject: "Reject",
  },
  memories: {
    title: "Memories",
    subtitle: "Pinned profile, active memories, and the evolution timeline.",
    addMemory: "+ Add Memory",
    addMemorySubmit: "Add Memory",
    showHistory: "Show Superseded History",
    briefing: "Agent Briefing",
    under500: "under 500 tokens",
    tokens: "{count} tokens",
    newMemory: "New memory",
    newMemoryPlaceholder: "A durable preference, principle, or fact",
    memoryKind: "Memory kind",
    pinnedSection: "Pinned Core Profile & Preferences",
    pinnedEmpty: "No pinned memories yet.",
    activeSection: "Active Evolving Memories",
    activeEmpty: "No active memories in this space.",
    historySection: "Superseded History",
    historyEmpty: "No superseded memories.",
    superseded: "superseded",
    supersededBy: "Superseded by {id}",
    strength: "Strength",
    supersede: "Supersede",
    replacement: "Replacement memory",
    supersedeAria: "Supersede {id}",
    recalled: "Recalled {count}×",
  },
  graph: {
    title: "Knowledge Graph",
    highlightEntity: "Highlight entity",
    highlightPlaceholder: "Highlight an entity",
    zoomOut: "Zoom out",
    zoomIn: "Zoom in",
    resetView: "Reset view",
    filters: "Filters",
    maxNodes: "Max Nodes",
    minMentions: "Min Mentions",
    spacing: "Spacing",
    rebuild: "Rebuild Clean Graph",
    rebuilding: "Rebuilding…",
    rebuilt: "{notes} / {entities} / {edges}",
    openNote: "Open Note",
    aria: "Knowledge graph",
    empty: "No entities in this space yet.",
    mentions: "{kind} · {count} mentions",
    connected: "Connected",
    noNeighbors: "No neighbors yet.",
    notes: "Notes",
    noNotes: "No linked notes.",
    memories: "Memories",
    noMemories: "No linked memories.",
    neighborsHighlighted: "Neighbors highlighted",
    kinds: {
      note: "Note",
      wikilink: "Wikilink",
      tag: "Tag",
      cjk: "CJK",
      term: "Term",
    },
    allSpacesTruncated:
      "Showing top {max} nodes across all spaces — select a Space above to inspect a single domain in full",
  },
  voice: {
    title: "Voice Capture",
    subtitle:
      "Local whisper-cs-asr over WebSocket or batch upload, with the Kora glossary injected as the prompt.",
    embedderModel: "embedder model",
    captureMode: "Capture mode",
    liveStream: "Live Stream (WS)",
    batchUpload: "Batch Upload",
    glossary: "Kora Glossary Prompt",
    glossaryEmpty: "No glossary terms for this space yet.",
    space: "Space",
    voiceSpace: "Voice space",
    speaker: "Speaker profile",
    denoise: "Denoise",
    stopRecording: "Stop recording",
    recordMic: "Record from Microphone",
    uploadAudio: "Upload Audio File",
    uploadAudioAria: "Upload audio file",
    dropAudio: "Drop a .wav, .m4a, or .mp3 file",
    liveTranscript: "Live transcript",
    listening: "Listening…",
    liveHint: "Start recording to stream 16 kHz PCM to whisper-cs-asr.",
    transcript: "Transcript",
    openSaved: "Open saved note",
    saveAsNote: "Save as Note",
    sendCorrection: "Send Correction to M4 Flywheel",
    savedNote: "Saved as a voice note.",
    correctionSent: "Correction sent to the M4 flywheel.",
    noAudio: "No audio captured.",
    micUnavailable: "Microphone is unavailable in this environment.",
    connecting: "Connecting…",
    connectingAria: "Connecting to ASR WebSocket",
    connected: "Connected: {url}",
    checking: "Checking",
    checkingAria: "Checking whisper-cs-asr",
    offline: "Offline",
    offlineAria: "whisper-cs-asr offline",
    openSettings: "Open Voice Engine Settings",
  },
  spotlight: {
    aria: "Spotlight search",
    query: "Spotlight query",
    placeholder: "Search notes and memories",
    searchMode: "Search mode",
    hybrid: "Hybrid RRF",
    bm25: "BM25",
    vector: "Vector",
    hint: "Search the local vault. Hybrid RRF fuses BM25 and vectors.",
    noMatches: "No matches.",
    notes: "Notes",
    memories: "Memories",
    navigate: "↑↓ navigate",
    openClose: "Enter open · Esc close",
    score: "score {score}",
    results: "Search results",
  },
  onboarding: {
    dialog: "Welcome to Kora",
    kicker: "Personal Context OS",
    title: "Welcome to Kora",
    subtitle: "Your local vault. Every agent's memory. Zero cloud LLM keys.",
    stepOf: "Step {n} of 3",
    step1Title: "Look & language",
    step1Hint: "Choose the language, appearance, and accent you want Kora to keep.",
    language: "Language",
    theme: "Appearance",
    light: "Light",
    dark: "Dark",
    accents: "Accent color",
    step2Title: "How Kora works",
    step2Hint: "Three local loops — notes, voice, and agent memory — stay on this machine.",
    cardNotesTitle: "Notes & Graph",
    cardNotesBody:
      "Write with Markdown and [[wikilinks]], import local folders, and explore the knowledge graph. Context is shared with any MCP-compatible AI agent — Kora never stores cloud LLM API keys.",
    cardVoiceTitle: "Local Voice & M4 Flywheel",
    cardVoiceBody:
      "Push-to-talk streams to local whisper-cs-asr with the Kora glossary injected. Corrections feed the M4 flywheel. Nothing leaves the LAN.",
    cardMcpTitle: "Standard MCP & Memory Inbox",
    cardMcpBody:
      "Add this standard mcp.json snippet to any MCP-compatible agent client (Cursor, Claude, Windsurf, Cline, Antigravity, etc.). Agent-proposed memories wait in your Inbox until you approve them.",
    copyMcp: "Copy MCP JSON",
    connectAgent: "Connect",
    step3Title: "Quick start",
    step3Hint: "Import a first folder and, if you like, launch the local voice engine.",
    importTitle: "Browse & import first folder",
    importBody: "Pick a local Markdown vault. Blank space names come from subfolders.",
    importAction: "Import folder",
    importedOk: "Imported {count} notes.",
    voiceTitle: "One-click local voice engine",
    voiceBody: "Start the managed whisper-cs-asr engine on this machine (Ollama-style).",
    voiceAction: "Launch local voice engine",
    voiceOk: "Voice engine is running on port {port}.",
    chooseFolder: "Choose a folder",
  },
  settings: {
    title: "Settings",
    subtitle: "Appearance, local voice engine, agent MCP, and vault maintenance.",
    appearanceTitle: "Appearance & Language",
    appearanceHint: "Language, light or dark chrome, and five calm accent colors.",
    chinese: "简体中文",
    english: "English",
    reopenGuide: "Re-open Welcome Guide",
    voiceTitle: "Voice Engine (Ollama-Style)",
    voiceHint: "Run a managed local whisper-cs-asr, or point Kora at an external URL.",
    modeLocal: "Local Managed",
    modeExternal: "External / Remote / Docker URL",
    models: "Discovered models",
    noModels: "No local models found. Browse a model folder or switch to an external URL.",
    modelFolder: "Browse Model Folder",
    repoPath: "Repo Path",
    browseRepo: "Browse",
    port: "Port",
    startEngine: "Start Engine",
    stopEngine: "Stop Engine",
    statusRunning: "Running",
    statusStopped: "Stopped",
    engineLogs: "Engine logs",
    externalUrl: "ASR server URL",
    saveTest: "Save & Test Connection",
    testOk: "Reachable at {url}",
    testFail: "Unreachable: {url}",
    mcpTitle: "Cross-Agent MCP Integration",
    mcpHint:
      "Add this standard mcp.json to any MCP-compatible agent client (Cursor, Claude, Windsurf, Cline, Antigravity, etc.). Agents write to Inbox, never straight into briefing.",
    koraHome: "$KORA_HOME",
    mcpExe: "mcp_exe_path",
    copyConfig: "Copy Config",
    copyMcpJson: "Copy MCP JSON",
    mcpDesktopOnly: "One-click agent connect is available in the Kora desktop app.",
    agentConnected: "Connected",
    agentDetected: "Detected",
    agentNotFound: "Not Found",
    agentConnect: "Connect",
    agentDisconnect: "Disconnect",
    agentSpaceWarning: "Path has spaces — register global PATH then reconnect",
    registerPath: "Register Global kora-mcp (PATH)",
    pathAdded: "Added {directory} to the User PATH",
    pathAlready: "{directory} is already on the User PATH",
    connectOk: "Connected {name}.",
    connectOkBackup: "Connected {name}. A .kora.bak backup was created.",
    disconnectOk: "Disconnected {name}.",
    vaultTitle: "Vault & Graph Maintenance",
    vaultHint: "Local counts and a one-click clean graph rebuild.",
    notes: "Notes",
    memories: "Memories",
    entities: "Entities",
    edges: "Edges",
    embedder: "Embedder",
    rebuild: "Rebuild Clean Graph",
    rebuilding: "Rebuilding…",
    rebuilt:
      "Rebuilt {notes} notes, {memories} memories, {entities} entities, {edges} edges.",
    sizeMb: "{size} MB",
    offlineNeural: "Offline Neural",
    reindex: "Reindex Embeddings",
    reindexing: "Reindexing…",
    reindexed: "{chunks} chunks / {memories} memories ({dim}d)",
  },
  accent: {
    indigo: "Indigo",
    emerald: "Emerald",
    amber: "Amber",
    rose: "Rose",
    slate: "Slate",
  },
};

type DeepString<T> = {
  [K in keyof T]: T[K] extends string ? string : DeepString<T[K]>;
};

type Messages = DeepString<typeof en>;

const zhCN: Messages = {
  common: {
    browse: "浏览",
    cancel: "取消",
    close: "关闭",
    copied: "已复制",
    copy: "复制",
    done: "完成",
    save: "保存",
    skip: "跳过",
    back: "上一步",
    next: "下一步",
    finish: "完成",
    local: "本地",
    pin: "钉选",
    unpin: "取消钉选",
    delete: "删除",
    confirmDelete: "确认删除",
    recommended: "推荐",
    refresh: "刷新",
  },
  app: {
    vaultUnreachable: "本地知识库无法连接",
    startingVault: "正在启动本地知识库…",
    indexingProgress: "正在后台升级语义向量索引 ({completed} / {total})，可正常浏览与搜索…",
  },
  sidebar: {
    search: "搜索",
    searchAria: "搜索，Ctrl+K",
    notes: "全部笔记",
    notesLabel: "全部笔记，{count}",
    inbox: "记忆收件箱",
    inboxLabel: "记忆收件箱，{count} 条待审",
    memories: "长期记忆",
    memoriesLabel: "长期记忆，{count}",
    graph: "知识图谱",
    voice: "语音捕捉",
    settings: "设置",
    spaces: "空间",
    filterBySpace: "按空间筛选",
    spaceFilter: "空间筛选",
    filterASpace: "筛选空间",
    allSpaces: "全部空间",
    all: "全部",
    lightMode: "浅色模式",
    darkMode: "深色模式",
    switchToLight: "切换到浅色模式",
    switchToDark: "切换到深色模式",
    localVault: "本地知识库",
    asrReachable: "本地语音引擎可达",
    asrUnreachable: "本地语音引擎不可达",
  },
  notes: {
    filterNotes: "筛选笔记",
    filterPlaceholder: "筛选",
    newNote: "新建笔记",
    importFile: "导入文件",
    importFolder: "导入文件夹",
    importFileAria: "导入 Markdown / PDF",
    dropFile: "放下 Markdown 或 PDF 文件",
    noNotes: "这个空间还没有笔记。",
    untitled: "未命名",
    emptyTitle: "选择一篇笔记，或新建一篇。",
    emptyHint: "导入 Markdown 与 PDF，或把文件拖到列表上。",
    editorMode: "编辑模式",
    edit: "编辑",
    split: "分栏",
    preview: "预览",
    copyDistill: "复制蒸馏提示",
    noteTitle: "笔记标题",
    noteSpace: "笔记空间",
    addTag: "添加标签",
    addTagPlaceholder: "添加标签",
    noteBody: "笔记正文",
    bodyPlaceholder: "用 Markdown 写作。用 [[双向链接]] 关联笔记。",
    unsaved: "未保存",
    saved: "已保存",
    saveHint: "{status} · Ctrl+S",
    noWikilink: "没有匹配 [[{target}]] 的笔记",
    importFolderTitle: "导入文件夹",
    importFolderHint:
      "导入会瞬间完成并立即支持全文检索与图谱；512 维离线神经向量将在后台静默生成，不阻塞任何操作。",
    browseFolder: "选择文件夹…",
    folderPath: "文件夹路径",
    spaceOverride: "空间覆盖",
    spaceOverridePlaceholder: "留空 = 按子文件夹名自动识别",
    imported: "imported",
    skipped: "skipped_unchanged",
    failed: "failed",
    import: "导入",
    importing: "正在导入…",
    clipUrl: "网页剪藏",
    clipUrlTitle: "网页剪藏",
    clipUrlHint: "把网页剪藏为本地 Markdown 笔记。",
    clipUrlField: "网址",
    clipUrlPlaceholder: "https://...",
    clipTitle: "标题",
    clipTitlePlaceholder: "可选自定义标题",
    clipSpace: "空间",
    clipTags: "标签",
    clipTagsPlaceholder: "逗号分隔的标签",
    clipSubmit: "剪藏",
    clipping: "正在剪藏…",
    clipSaved: "已剪藏 {title} · {count} 字",
  },
  inbox: {
    title: "记忆收件箱",
    subtitleBefore: "智能体通过",
    subtitleAfter: " 提出记忆。在你批准之前，它们不会进入活动库。",
    loading: "正在加载收件箱…",
    emptyTitle: "收件箱是空的",
    emptyBefore: "任意支持 MCP 的智能体用",
    emptyMid: " 阅读笔记，用",
    emptyAfter: " 核对冲突，再把可沉淀的原则放到这里。被拒绝和待审的卡片永远不会漏进 Briefing。",
    memoryText: "记忆正文",
    sources: "来源",
    conflicts: "冲突候选",
    approveSupersede: "批准并取代",
    approveNew: "作为新记忆批准",
    reject: "拒绝",
  },
  memories: {
    title: "长期记忆",
    subtitle: "钉选的人物画像、活动记忆，以及演化时间线。",
    addMemory: "+ 添加记忆",
    addMemorySubmit: "添加记忆",
    showHistory: "显示已被取代的历史",
    briefing: "智能体 Briefing",
    under500: "少于 500 token",
    tokens: "{count} tokens",
    newMemory: "新记忆",
    newMemoryPlaceholder: "一条可长期保留的偏好、原则或事实",
    memoryKind: "记忆类型",
    pinnedSection: "钉选的核心画像与偏好",
    pinnedEmpty: "还没有钉选的记忆。",
    activeSection: "活动中的演化记忆",
    activeEmpty: "这个空间没有活动记忆。",
    historySection: "已被取代的历史",
    historyEmpty: "没有已被取代的记忆。",
    superseded: "已取代",
    supersededBy: "被 {id} 取代",
    strength: "强度",
    supersede: "取代",
    replacement: "替代记忆",
    supersedeAria: "取代 {id}",
    recalled: "已召回 {count} 次",
  },
  graph: {
    title: "知识图谱",
    highlightEntity: "高亮实体",
    highlightPlaceholder: "高亮一个实体",
    zoomOut: "缩小",
    zoomIn: "放大",
    resetView: "重置视图",
    filters: "筛选",
    maxNodes: "最大节点数",
    minMentions: "最少提及",
    spacing: "间距",
    rebuild: "重建干净图谱",
    rebuilding: "正在重建…",
    rebuilt: "{notes} / {entities} / {edges}",
    openNote: "打开笔记",
    aria: "知识图谱",
    empty: "这个空间还没有实体。",
    mentions: "{kind} · {count} 次提及",
    connected: "相连",
    noNeighbors: "还没有邻居。",
    notes: "笔记",
    noNotes: "没有关联笔记。",
    memories: "记忆",
    noMemories: "没有关联记忆。",
    neighborsHighlighted: "已高亮邻居",
    kinds: {
      note: "笔记",
      wikilink: "双向链接",
      tag: "标签",
      cjk: "中文",
      term: "术语",
    },
    allSpacesTruncated: "当前显示全部空间 Top {max} 节点，点击上方空间标签可查看单一领域完整图谱",
  },
  voice: {
    title: "语音捕捉",
    subtitle: "通过 WebSocket 或批量上传调用本地 whisper-cs-asr，并把 Kora 术语表注入为 prompt。",
    embedderModel: "embedder model",
    captureMode: "采集模式",
    liveStream: "实时流转（WS）",
    batchUpload: "批量上传",
    glossary: "Kora 术语表 Prompt",
    glossaryEmpty: "这个空间还没有术语。",
    space: "空间",
    voiceSpace: "语音空间",
    speaker: "说话人档案",
    denoise: "降噪",
    stopRecording: "停止录音",
    recordMic: "从麦克风录音",
    uploadAudio: "上传音频文件",
    uploadAudioAria: "上传音频文件",
    dropAudio: "放下 .wav、.m4a 或 .mp3 文件",
    liveTranscript: "实时转写",
    listening: "正在聆听…",
    liveHint: "开始录音，向 whisper-cs-asr 推送 16 kHz PCM。",
    transcript: "转写稿",
    openSaved: "打开已保存笔记",
    saveAsNote: "保存为笔记",
    sendCorrection: "把更正发给 M4 飞轮",
    savedNote: "已保存为语音笔记。",
    correctionSent: "更正已发给 M4 飞轮。",
    noAudio: "没有采集到音频。",
    micUnavailable: "当前环境无法使用麦克风。",
    connecting: "正在连接…",
    connectingAria: "正在连接 ASR WebSocket",
    connected: "已连接：{url}",
    checking: "正在检查",
    checkingAria: "正在检查 whisper-cs-asr",
    offline: "离线",
    offlineAria: "whisper-cs-asr offline",
    openSettings: "前往设置启动语音引擎",
  },
  spotlight: {
    aria: "Spotlight search",
    query: "Spotlight query",
    placeholder: "搜索笔记和记忆",
    searchMode: "搜索模式",
    hybrid: "Hybrid RRF",
    bm25: "BM25",
    vector: "Vector",
    hint: "搜索本地知识库。Hybrid RRF 融合 BM25 与向量。",
    noMatches: "没有匹配。",
    notes: "笔记",
    memories: "记忆",
    navigate: "↑↓ 移动",
    openClose: "Enter 打开 · Esc 关闭",
    score: "score {score}",
    results: "搜索结果",
  },
  onboarding: {
    dialog: "欢迎使用 Kora",
    kicker: "个人上下文操作系统",
    title: "欢迎使用 Kora",
    subtitle: "你的本地知识库。每个智能体的长期记忆。零云端大模型密钥。",
    stepOf: "第 {n} 步，共 3 步",
    step1Title: "语言与外观",
    step1Hint: "选择 Kora 记住的语言、外观和强调色。",
    language: "语言",
    theme: "外观",
    light: "浅色",
    dark: "深色",
    accents: "强调色",
    step2Title: "Kora 如何工作",
    step2Hint: "笔记、语音、智能体记忆三条回路都留在这台机器上。",
    cardNotesTitle: "笔记与图谱",
    cardNotesBody:
      "用 Markdown 和 [[双链]] 写作、导入本地文件夹、浏览知识图谱。上下文可直接供任意支持 MCP 的智能体读取 —— Kora 从不保存云端大模型 API 密钥。",
    cardVoiceTitle: "本地语音与 M4 飞轮",
    cardVoiceBody:
      "按住说话，流转到本地 whisper-cs-asr，并注入 Kora 术语表。更正进入 M4 飞轮。数据不出局域网。",
    cardMcpTitle: "标准 MCP 协议与记忆收件箱",
    cardMcpBody:
      "将下方标准 mcp.json 填入任意支持 MCP 的智能体客户端（如 Cursor、Claude、Windsurf、Cline、Antigravity 等）。智能体提议的记忆先进入收件箱，由你批准后才会生效。",
    copyMcp: "复制通用 MCP 配置",
    connectAgent: "一键接入",
    step3Title: "快速开始",
    step3Hint: "导入第一个文件夹，也可以一键拉起本地语音引擎。",
    importTitle: "浏览并导入第一个文件夹",
    importBody: "选择本地 Markdown 库。空间名可从子文件夹自动识别。",
    importAction: "导入文件夹",
    importedOk: "已导入 {count} 篇笔记。",
    voiceTitle: "一键启动本地语音引擎",
    voiceBody: "在本机以 Ollama 风格拉起托管的 whisper-cs-asr。",
    voiceAction: "启动本地语音引擎",
    voiceOk: "语音引擎已在端口 {port} 运行。",
    chooseFolder: "选择文件夹",
  },
  settings: {
    title: "设置",
    subtitle: "外观、本地语音引擎、智能体 MCP，以及知识库维护。",
    appearanceTitle: "外观与语言",
    appearanceHint: "语言、浅色或深色界面，以及五种克制的强调色。",
    chinese: "简体中文",
    english: "English",
    reopenGuide: "重新打开欢迎向导",
    voiceTitle: "语音引擎（Ollama 风格）",
    voiceHint: "托管本地 whisper-cs-asr，或让 Kora 指向外部地址。",
    modeLocal: "本地托管",
    modeExternal: "外部 / 远程 / Docker 地址",
    models: "发现的模型",
    noModels: "没有找到本地模型。浏览模型文件夹，或改用外部地址。",
    modelFolder: "浏览模型文件夹",
    repoPath: "仓库路径",
    browseRepo: "浏览",
    port: "端口",
    startEngine: "启动引擎",
    stopEngine: "停止引擎",
    statusRunning: "运行中",
    statusStopped: "已停止",
    engineLogs: "引擎日志",
    externalUrl: "ASR 服务地址",
    saveTest: "保存并测试连接",
    testOk: "可访问 {url}",
    testFail: "无法访问：{url}",
    mcpTitle: "跨智能体 MCP 接入",
    mcpHint:
      "将下方标准 mcp.json 填入任意支持 MCP 的智能体客户端（如 Cursor、Claude、Windsurf、Cline、Antigravity 等）。智能体只写入收件箱，不会直接进入 Briefing。",
    koraHome: "$KORA_HOME",
    mcpExe: "mcp_exe_path",
    copyConfig: "复制配置",
    copyMcpJson: "复制 MCP JSON",
    mcpDesktopOnly: "一键接入仅在 Kora 桌面应用中可用。",
    agentConnected: "已接入",
    agentDetected: "已检测到",
    agentNotFound: "未安装",
    agentConnect: "一键接入",
    agentDisconnect: "断开",
    agentSpaceWarning: "路径含空格，建议点下方注册全局命令后重新接入",
    registerPath: "注册全局 kora-mcp 命令 (PATH)",
    pathAdded: "已将 {directory} 加入用户 PATH",
    pathAlready: "{directory} 已在用户 PATH 中",
    connectOk: "已接入 {name}。",
    connectOkBackup: "已接入 {name}。已创建 .kora.bak 备份。",
    disconnectOk: "已断开 {name}。",
    vaultTitle: "知识库与图谱维护",
    vaultHint: "本地计数，以及一键重建干净图谱。",
    notes: "笔记",
    memories: "记忆",
    entities: "实体",
    edges: "边",
    embedder: "嵌入模型",
    rebuild: "重建干净图谱",
    rebuilding: "正在重建…",
    rebuilt: "已重建 {notes} 篇笔记、{memories} 条记忆、{entities} 个实体、{edges} 条边。",
    sizeMb: "{size} MB",
    offlineNeural: "离线神经网络",
    reindex: "重建语义向量",
    reindexing: "正在重建…",
    reindexed: "{chunks} 个切片 / {memories} 条记忆（{dim} 维）",
  },
  accent: {
    indigo: "靛蓝",
    emerald: "翠绿",
    amber: "琥珀",
    rose: "玫瑰",
    slate: "石板",
  },
};

const DICTIONARIES: Record<Locale, Messages> = {
  en,
  "zh-CN": zhCN,
};

export type TranslateFn = (key: string, vars?: Record<string, string | number>) => string;

interface I18nContextValue {
  locale: Locale;
  setLocale: (locale: Locale) => void;
  accent: AccentPreset;
  setAccent: (accent: AccentPreset) => void;
  t: TranslateFn;
}

const I18nContext = createContext<I18nContextValue | null>(null);

export function I18nProvider({
  children,
  theme,
}: {
  children: ReactNode;
  theme: ThemeMode;
}) {
  const [locale, setLocaleState] = useState<Locale>(() => readStoredLocale());
  const [accent, setAccentState] = useState<AccentPreset>(() => readStoredAccent());

  useLayoutEffect(() => {
    applyAccent(accent, theme);
  }, [accent, theme]);

  const setLocale = useCallback((next: Locale) => {
    setLocaleState(next);
    writeStorage(LOCALE_KEY, next);
  }, []);

  const setAccent = useCallback((next: AccentPreset) => {
    setAccentState(next);
    writeStorage(ACCENT_KEY, next);
  }, []);

  const t = useCallback<TranslateFn>(
    (key, vars) => interpolate(lookup(locale, key), vars),
    [locale],
  );

  const value = useMemo<I18nContextValue>(
    () => ({ locale, setLocale, accent, setAccent, t }),
    [accent, locale, setAccent, setLocale, t],
  );

  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}

export function useI18n(): I18nContextValue {
  const context = useContext(I18nContext);
  if (!context) {
    throw new Error("useI18n must be used within I18nProvider");
  }
  return context;
}

export function readStoredLocale(): Locale {
  try {
    const stored = localStorage.getItem(LOCALE_KEY);
    if (stored === "zh-CN" || stored === "en") return stored;
  } catch {
    // Storage may be blocked in private contexts.
  }
  if (typeof navigator !== "undefined" && navigator.language?.toLowerCase().startsWith("zh")) {
    return "zh-CN";
  }
  return "en";
}

export function readStoredAccent(): AccentPreset {
  try {
    const stored = localStorage.getItem(ACCENT_KEY);
    if (stored && isAccentPreset(stored)) return stored;
  } catch {
    // Storage may be blocked in private contexts.
  }
  return "indigo";
}

export function isOnboardingDone(): boolean {
  try {
    return localStorage.getItem(ONBOARDING_KEY) === "1";
  } catch {
    return false;
  }
}

export function markOnboardingDone(): void {
  writeStorage(ONBOARDING_KEY, "1");
}

export function applyAccent(accent: AccentPreset, theme: ThemeMode): void {
  if (typeof document === "undefined") return;
  const hex = ACCENT_COLORS[accent][theme];
  const root = document.documentElement;
  root.style.setProperty("--color-accent", hex);
  root.dataset.accent = accent;
}

function isAccentPreset(value: string): value is AccentPreset {
  return ACCENT_PRESETS.includes(value as AccentPreset);
}

function writeStorage(key: string, value: string): void {
  try {
    localStorage.setItem(key, value);
  } catch {
    // Persistence is best-effort when storage is blocked.
  }
}

function lookup(locale: Locale, path: string): string {
  const fromLocale = getPath(DICTIONARIES[locale], path);
  if (fromLocale !== undefined) return fromLocale;
  return getPath(DICTIONARIES.en, path) ?? path;
}

function getPath(source: unknown, path: string): string | undefined {
  let current: unknown = source;
  for (const part of path.split(".")) {
    if (typeof current !== "object" || current === null || !(part in current)) return undefined;
    current = (current as Record<string, unknown>)[part];
  }
  return typeof current === "string" ? current : undefined;
}

function interpolate(template: string, vars?: Record<string, string | number>): string {
  if (!vars) return template;
  return template.replace(/\{(\w+)\}/g, (match, name: string) => {
    const value = vars[name];
    return value === undefined ? match : String(value);
  });
}
