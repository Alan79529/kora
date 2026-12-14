//! Scale benchmark for Kora v2 over realistic bilingual notes and evolving memories.
//!
//! ```text
//! cargo run --release -p kora-core --example perf_bench -- [options]
//!   --scales 1000,5000,10000   note counts, grown incrementally in one vault
//!   --memories 2000            active / pinned / inbox / superseded mix
//!   --iters 60                 timed samples per operation
//!   --max-secs 90              per-operation time cap (slow builds record fewer samples)
//!   --label after              tag for the result file name
//!   --home <dir>               vault directory (default: <workspace>/target/kora-perf-bench/<label>)
//!   --keep                     keep the vault after the run
//! ```
#![forbid(unsafe_code)]

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use kora_core::{
    CreateMemoryInput, KoraEngine, KoraResult, LocalBilingualEmbedder, NoteInput,
    ProposeMemoryInput, SearchMode, SearchQuery,
};

const SPACES: [&str; 5] = [
    "uav-mec-rl",
    "agent-dev",
    "small-model-rl",
    "reading",
    "general",
];
const SPACE_WEIGHTS: [u64; 5] = [30, 25, 20, 15, 10];

const QUERIES: [&str; 10] = [
    "多无人机 MEC offloading",
    "MAPPO 轨迹规划",
    "SQLite WAL 并发",
    "GRPO 微调 小模型",
    "边缘计算 任务卸载 latency",
    "agent 工具调用 MCP stdio",
    "LoRA 量化 bf16",
    "Transformer 注意力机制 论文阅读",
    "知识图谱 wikilink 混合检索",
    "周复盘 Zettelkasten 工作流",
];

const NEIGHBOR_ENTITIES: [&str; 5] = ["MAPPO", "SQLite", "GRPO", "MEC", "LoRA"];

struct Vocab {
    terms: &'static [&'static str],
    cjk: &'static [&'static str],
    links: &'static [&'static str],
    tags: &'static [&'static str],
    topics: &'static [&'static str],
}

const VOCAB: [Vocab; 5] = [
    Vocab {
        terms: &[
            "MAPPO",
            "MEC",
            "UAV",
            "multi-UAV",
            "offloading",
            "DDPG",
            "QoS",
            "SINR",
            "CVXPY",
            "PPO",
            "A2G",
            "trajectory",
            "latency",
            "IPPO",
            "MADDPG",
            "OFDMA",
        ],
        cjk: &[
            "多无人机",
            "轨迹规划",
            "任务卸载",
            "边缘计算",
            "信道增益",
            "能耗优化",
            "时延约束",
            "强化学习",
            "协同决策",
            "资源分配",
        ],
        links: &["MAPPO", "Multi-UAV MEC", "轨迹优化", "Offloading Survey"],
        tags: &["uav-mec-rl", "mappo", "mec"],
        topics: &[
            "多无人机 MEC 任务卸载",
            "MAPPO 轨迹规划",
            "A2G 信道建模",
            "能耗时延联合优化",
        ],
    },
    Vocab {
        terms: &[
            "MCP",
            "JSON-RPC",
            "SQLite",
            "WAL",
            "FTS5",
            "Tauri",
            "Axum",
            "tokio",
            "RRF",
            "BM25",
            "kora-mcp",
            "sqlite-vec",
            "stdio",
            "ONNX",
            "busy_timeout",
        ],
        cjk: &[
            "并发写入",
            "上下文工程",
            "工具调用",
            "记忆收件箱",
            "混合检索",
            "知识图谱",
            "向量索引",
            "进程隔离",
        ],
        links: &["SQLite WAL", "Kora MCP", "Hybrid Search", "Agent Memory"],
        tags: &["agent-dev", "sqlite", "mcp"],
        topics: &[
            "SQLite WAL 并发",
            "MCP 工具设计",
            "混合检索 RRF",
            "Agent 记忆治理",
        ],
    },
    Vocab {
        terms: &[
            "GRPO",
            "DPO",
            "LoRA",
            "QLoRA",
            "Qwen2.5",
            "vLLM",
            "bf16",
            "KL-penalty",
            "reward-model",
            "SFT",
            "PEFT",
            "GSM8K",
        ],
        cjk: &[
            "小模型",
            "微调",
            "奖励建模",
            "量化",
            "推理加速",
            "样本效率",
            "长度惩罚",
            "课程学习",
        ],
        links: &["GRPO", "LoRA", "Reward Model", "DPO vs GRPO"],
        tags: &["small-model-rl", "grpo", "lora"],
        topics: &[
            "GRPO 微调 小模型",
            "LoRA 量化实验",
            "奖励建模笔记",
            "推理加速 vLLM",
        ],
    },
    Vocab {
        terms: &[
            "Transformer",
            "attention",
            "RLHF",
            "Chinchilla",
            "scaling-law",
            "arXiv",
            "NeurIPS",
            "ICLR",
            "GPT-4",
            "BERT",
        ],
        cjk: &[
            "论文阅读",
            "读书笔记",
            "注意力机制",
            "缩放定律",
            "综述",
            "实验设计",
            "复现细节",
        ],
        links: &["Attention Is All You Need", "Scaling Laws", "RLHF Survey"],
        tags: &["reading", "paper"],
        topics: &["Transformer 论文阅读", "缩放定律综述", "RLHF 读书笔记"],
    },
    Vocab {
        terms: &[
            "Obsidian",
            "Zettelkasten",
            "PARA",
            "Markdown",
            "Git",
            "Windows",
            "PowerShell",
            "CUDA",
            "OKR",
        ],
        cjk: &[
            "个人知识库",
            "时间管理",
            "周复盘",
            "写作习惯",
            "工作流",
            "备份策略",
            "深度工作",
        ],
        links: &["Weekly Review", "Zettelkasten", "Backup Plan"],
        tags: &["general", "workflow"],
        topics: &["周复盘", "个人知识库工作流", "备份策略"],
    },
];

const CAMEL_PREFIX: [&str; 20] = [
    "Trajectory",
    "Offload",
    "Channel",
    "Reward",
    "Memory",
    "Inbox",
    "Graph",
    "Search",
    "Chunk",
    "Token",
    "Policy",
    "Critic",
    "Energy",
    "Latency",
    "Space",
    "Vector",
    "Briefing",
    "Glossary",
    "Agent",
    "Session",
];
const CAMEL_SUFFIX: [&str; 15] = [
    "Planner",
    "Scheduler",
    "Estimator",
    "Buffer",
    "Store",
    "Index",
    "Router",
    "Encoder",
    "Tracker",
    "Solver",
    "Builder",
    "Cache",
    "Monitor",
    "Adapter",
    "Loader",
];

const AUTHORS: [&str; 30] = [
    "Zhang", "Wang", "Li", "Liu", "Chen", "Yang", "Huang", "Zhao", "Wu", "Zhou", "Xu", "Sun", "Ma",
    "Zhu", "Hu", "Guo", "He", "Lin", "Luo", "Gao", "Smith", "Brown", "Lee", "Kim", "Silver",
    "Schulman", "Sutton", "Vaswani", "Hinton", "Bengio",
];
const VERBS: [&str; 20] = [
    "load", "build", "sync", "rank", "merge", "split", "embed", "score", "plan", "route", "train",
    "eval", "parse", "flush", "decay", "pin", "prune", "sample", "cache", "export",
];
const NOUNS: [&str; 30] = [
    "chunks",
    "vectors",
    "edges",
    "memories",
    "inbox",
    "glossary",
    "briefing",
    "policy",
    "critic",
    "rollout",
    "reward",
    "channel",
    "trajectory",
    "tasks",
    "queue",
    "batch",
    "tokens",
    "spans",
    "graph",
    "notes",
    "spaces",
    "index",
    "logits",
    "grads",
    "buffer",
    "config",
    "metrics",
    "checkpoint",
    "dataset",
    "prompt",
];

/// Deterministic SplitMix64 so every run indexes the same corpus.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    /// Zipf-like skew toward low indexes, so a few hubs dominate the graph.
    fn skewed(&mut self, n: usize) -> usize {
        let a = self.below(n);
        let b = self.below(n);
        a.min(b)
    }

    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.skewed(items.len())]
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
}

struct Options {
    scales: Vec<usize>,
    memories: usize,
    iters: usize,
    max_secs: u64,
    label: String,
    home: Option<PathBuf>,
    keep: bool,
}

fn parse_options() -> Options {
    let mut options = Options {
        scales: vec![1_000, 5_000, 10_000],
        memories: 2_000,
        iters: 60,
        max_secs: 90,
        label: "run".to_string(),
        home: None,
        keep: false,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().unwrap_or_else(|| panic!("{arg} needs a value"));
        match arg.as_str() {
            "--scales" => {
                options.scales = value()
                    .split(',')
                    .map(|part| part.trim().parse().expect("scale"))
                    .collect();
                options.scales.sort_unstable();
            }
            "--memories" => options.memories = value().parse().expect("memories"),
            "--iters" => options.iters = value().parse().expect("iters"),
            "--max-secs" => options.max_secs = value().parse().expect("max-secs"),
            "--label" => options.label = value(),
            "--home" => options.home = Some(PathBuf::from(value())),
            "--keep" => options.keep = true,
            other => panic!("unknown option {other}"),
        }
    }
    options
}

fn pick_space(rng: &mut Rng) -> usize {
    let total: u64 = SPACE_WEIGHTS.iter().sum();
    let mut roll = rng.next() % total;
    for (index, weight) in SPACE_WEIGHTS.iter().enumerate() {
        if roll < *weight {
            return index;
        }
        roll -= weight;
    }
    SPACES.len() - 1
}

fn camel(rng: &mut Rng) -> String {
    format!(
        "{}{}",
        CAMEL_PREFIX[rng.skewed(CAMEL_PREFIX.len())],
        CAMEL_SUFFIX[rng.below(CAMEL_SUFFIX.len())]
    )
}

fn sentence(rng: &mut Rng, vocab: &Vocab, other: &Vocab) -> String {
    let source = if rng.chance(20) { other } else { vocab };
    let t1 = rng.pick(source.terms);
    let t2 = rng.pick(vocab.terms);
    let c1 = rng.pick(vocab.cjk);
    let c2 = rng.pick(source.cjk);
    let link = rng.pick(vocab.links);
    let tag = rng.pick(vocab.tags);
    let ident = camel(rng);
    let cite = format!(
        "{}{}",
        AUTHORS[rng.skewed(AUTHORS.len())],
        2015 + rng.below(12)
    );
    let snake = format!(
        "{}_{}",
        VERBS[rng.skewed(VERBS.len())],
        NOUNS[rng.below(NOUNS.len())]
    );
    match rng.below(9) {
        7 => format!("参考 {cite} 的实现，函数 {snake} 负责{c1}，与 {t1} 对齐。"),
        8 => format!("See {cite} for the {t1} ablation; `{snake}` reproduces the {c2} setup."),
        0 => format!("{c1}场景下，我们用 {t1} 结合 {t2} 来处理{c2}问题。"),
        1 => format!(
            "Key insight: {t1} improves {c1} when combined with {t2} under {c2} constraints."
        ),
        2 => format!("实验记录：{t1} 在{c1}任务上比 {t2} 收敛更快，参见 [[{link}]]。"),
        3 => format!("TODO: compare {t1} vs {t2} for {c1}; see [[{link}]] and #{tag} later."),
        4 => format!("{c1}与{c2}之间存在权衡，{t1} 的 baseline 需要重新调参，{ident} 负责记录。"),
        5 => format!("The {ident} wraps {t1} so that {c2} stays deterministic across runs."),
        _ => format!("复盘：{c2}阶段的瓶颈在 {t2}，下一步把 {ident} 接到 {t1} 上。"),
    }
}

fn paragraph(rng: &mut Rng, vocab: &Vocab, other: &Vocab) -> String {
    let count = 2 + rng.below(4);
    (0..count)
        .map(|_| sentence(rng, vocab, other))
        .collect::<Vec<_>>()
        .join(" ")
}

fn note_input(rng: &mut Rng, index: usize) -> NoteInput {
    let space_index = pick_space(rng);
    let vocab = &VOCAB[space_index];
    let other = &VOCAB[rng.below(VOCAB.len())];
    let topic = rng.pick(vocab.topics);
    let title = format!("{topic} 笔记 {index}");
    let mut body = String::new();
    let _ = writeln!(body, "# {title}\n");
    body.push_str(&paragraph(rng, vocab, other));
    body.push_str("\n\n## 方法 Method\n\n");
    for _ in 0..(1 + rng.below(3)) {
        body.push_str(&paragraph(rng, vocab, other));
        body.push_str("\n\n");
    }
    if rng.chance(60) {
        let ident = camel(rng);
        let term = rng.pick(vocab.terms);
        let _ = write!(
            body,
            "```python\nclass {ident}:\n    \"\"\"{term} helper\"\"\"\n    def step(self, x):\n        return x * {}\n```\n\n",
            rng.below(97) + 2
        );
    }
    body.push_str("## 结论 Notes\n\n");
    body.push_str(&paragraph(rng, vocab, other));
    let _ = write!(
        body,
        "\n\n第 {index} 次记录。 #{} #{}\n",
        rng.pick(vocab.tags),
        rng.pick(vocab.tags)
    );
    NoteInput {
        title,
        body,
        space: SPACES[space_index].to_string(),
        tags: vec![rng.pick(vocab.tags).to_string()],
        source: "bench".to_string(),
    }
}

fn memory_text(rng: &mut Rng, space_index: usize, serial: usize) -> String {
    let vocab = &VOCAB[space_index];
    let t1 = rng.pick(vocab.terms);
    let t2 = rng.pick(vocab.terms);
    let c1 = rng.pick(vocab.cjk);
    match rng.below(4) {
        0 => format!("偏好：在{c1}相关工作中优先使用 {t1} 而不是 {t2}（记录 {serial}）。"),
        1 => format!(
            "Principle: keep {t1} experiments reproducible before touching {c1} ({serial})."
        ),
        2 => format!("结论：{t1} 在{c1}上的效果稳定优于 {t2}，第 {serial} 次验证。"),
        _ => format!("Fact: {t2} configuration for {c1} lives next to the {t1} notes ({serial})."),
    }
}

const KINDS: [&str; 5] = ["profile", "preference", "principle", "conclusion", "fact"];

fn seed_memories(
    engine: &KoraEngine,
    rng: &mut Rng,
    total: usize,
) -> KoraResult<(usize, usize, usize, usize)> {
    let inbox = total / 4;
    let superseded = total / 5;
    let pinned = total / 20;
    let base_active = total - inbox - superseded * 2;
    let mut old_ids = Vec::with_capacity(superseded);
    let mut serial = 0usize;
    let mut next_input = |rng: &mut Rng, pinned: bool| {
        serial += 1;
        let space_index = pick_space(rng);
        CreateMemoryInput {
            text: memory_text(rng, space_index, serial),
            kind: Some(KINDS[rng.below(KINDS.len())].to_string()),
            space: Some(SPACES[space_index].to_string()),
            importance: Some(0.3 + (rng.below(70) as f64) / 100.0),
            source_agent: Some("bench".to_string()),
            source_doc_ids: Vec::new(),
            supersedes_hint: None,
            pinned,
        }
    };
    for index in 0..base_active {
        let input = next_input(rng, index < pinned);
        engine.create_memory(&input)?;
    }
    for _ in 0..superseded {
        let input = next_input(rng, false);
        old_ids.push(engine.create_memory(&input)?.id);
    }
    for old in &old_ids {
        let input = next_input(rng, false);
        engine.supersede_memory(old, &input)?;
    }
    for _ in 0..inbox {
        let input = next_input(rng, false);
        engine.propose_memory(&ProposeMemoryInput {
            text: input.text,
            kind: input.kind,
            space: input.space,
            importance: input.importance,
            source_agent: Some("bench-agent".to_string()),
            source_doc_ids: Vec::new(),
            supersedes_hint: None,
        })?;
    }
    Ok((base_active + superseded, pinned, inbox, superseded))
}

struct Stats {
    op: String,
    samples: usize,
    p50: f64,
    p95: f64,
    p99: f64,
    mean: f64,
}

fn percentile(sorted: &[f64], pct: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    let rank = ((pct / 100.0) * sorted.len() as f64).ceil() as usize;
    sorted[rank.clamp(1, sorted.len()) - 1]
}

fn summarize(op: &str, mut samples: Vec<f64>) -> Stats {
    samples.sort_by(f64::total_cmp);
    let mean = samples.iter().sum::<f64>() / samples.len().max(1) as f64;
    Stats {
        op: op.to_string(),
        samples: samples.len(),
        p50: percentile(&samples, 50.0),
        p95: percentile(&samples, 95.0),
        p99: percentile(&samples, 99.0),
        mean,
    }
}

/// One untimed warmup call, then up to `iters` samples or until `max` elapses.
fn measure(
    op: &str,
    iters: usize,
    max: Duration,
    mut run: impl FnMut(usize) -> KoraResult<()>,
) -> Stats {
    let started = Instant::now();
    run(0).unwrap_or_else(|err| panic!("{op} warmup failed: {err}"));
    let mut samples = Vec::with_capacity(iters);
    for index in 0..iters {
        if index > 0 && started.elapsed() > max {
            break;
        }
        let at = Instant::now();
        run(index + 1).unwrap_or_else(|err| panic!("{op} failed: {err}"));
        samples.push(at.elapsed().as_secs_f64() * 1_000.0);
    }
    let stats = summarize(op, samples);
    eprintln!(
        "    {:<34} n={:<3} p50={:>9.3}ms p95={:>9.3}ms p99={:>9.3}ms",
        stats.op, stats.samples, stats.p50, stats.p95, stats.p99
    );
    stats
}

fn fnv(hash: &mut u64, text: &str) {
    for byte in text.as_bytes() {
        *hash ^= u64::from(*byte);
        *hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    *hash ^= 0xff;
    *hash = hash.wrapping_mul(0x100_0000_01b3);
}

/// Order-sensitive digest of deterministic graph and glossary output, for before/after parity.
fn fingerprint(engine: &KoraEngine) -> KoraResult<String> {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for space in [Some("uav-mec-rl"), None] {
        let snapshot = engine.graph_snapshot(space, 120)?;
        for node in &snapshot.nodes {
            fnv(&mut hash, &node.name);
            fnv(&mut hash, &node.mention_count.to_string());
            fnv(&mut hash, &node.doc_ids.len().to_string());
        }
        fnv(&mut hash, &snapshot.edges.len().to_string());
    }
    for entity in NEIGHBOR_ENTITIES {
        for hops in [1, 2] {
            let hood = engine.graph_neighbors(entity, hops, 30)?;
            fnv(&mut hash, &hood.matched.name);
            for node in &hood.nodes {
                fnv(&mut hash, &node.name);
            }
            fnv(&mut hash, &hood.edges.len().to_string());
            fnv(&mut hash, &hood.doc_ids.len().to_string());
        }
    }
    fnv(
        &mut hash,
        &engine.export_glossary(Some("uav-mec-rl"), 180)?.prompt,
    );
    fnv(&mut hash, &engine.export_glossary(None, 180)?.prompt);
    Ok(format!("{hash:016x}"))
}

fn dir_size(path: &Path) -> u64 {
    std::fs::read_dir(path)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.metadata().map(|meta| meta.len()).unwrap_or(0))
                .sum()
        })
        .unwrap_or(0)
}

struct ScaleReport {
    notes: usize,
    fill_rate: f64,
    entity_count: i64,
    edge_count: i64,
    index_mb: f64,
    fingerprint: String,
    stats: Vec<Stats>,
}

fn main() -> KoraResult<()> {
    let options = parse_options();
    let home = options.home.clone().unwrap_or_else(|| {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/kora-perf-bench")
            .join(&options.label)
    });
    if home.exists() {
        std::fs::remove_dir_all(&home).expect("clear bench home");
    }
    let max = Duration::from_secs(options.max_secs);
    let engine = KoraEngine::open(Some(&home), Box::new(LocalBilingualEmbedder))?;
    let mut rng = Rng(0x4b4f_5241_7632);
    eprintln!(
        "kora perf_bench [{}] home={}",
        options.label,
        home.display()
    );

    let seeded = Instant::now();
    let (active, pinned, inbox, superseded) = seed_memories(&engine, &mut rng, options.memories)?;
    eprintln!(
        "  seeded {} memories (active {active}, pinned {pinned}, inbox {inbox}, superseded {superseded}) in {:.1}s",
        options.memories,
        seeded.elapsed().as_secs_f64()
    );

    let mut doc_ids: Vec<String> = Vec::new();
    let mut reports = Vec::new();
    for &scale in &options.scales {
        let timed_from = scale.saturating_sub(options.iters).max(doc_ids.len());
        let fill_start = Instant::now();
        let fill_from = doc_ids.len();
        let mut create_samples = Vec::new();
        while doc_ids.len() < scale {
            let input = note_input(&mut rng, doc_ids.len());
            let at = Instant::now();
            let record = engine.create_note(&input)?;
            if doc_ids.len() >= timed_from {
                create_samples.push(at.elapsed().as_secs_f64() * 1_000.0);
            }
            doc_ids.push(record.id);
            if doc_ids.len().is_multiple_of(1_000) {
                eprintln!(
                    "  indexed {} notes ({:.1}s)",
                    doc_ids.len(),
                    fill_start.elapsed().as_secs_f64()
                );
            }
        }
        let fill_secs = fill_start.elapsed().as_secs_f64();
        let fill_rate = (scale - fill_from) as f64 / fill_secs.max(1e-9);
        eprintln!("  == scale {scale} notes ==");
        let mut stats = Vec::new();
        let create = summarize("create_note (incremental index)", create_samples);
        eprintln!(
            "    {:<34} n={:<3} p50={:>9.3}ms p95={:>9.3}ms p99={:>9.3}ms",
            create.op, create.samples, create.p50, create.p95, create.p99
        );
        stats.push(create);

        let mut update_rng = Rng(scale as u64);
        let ids = doc_ids.clone();
        stats.push(measure(
            "update_note (re-index)",
            options.iters,
            max,
            |_| {
                let id = &ids[update_rng.below(ids.len())];
                let mut input = note_input(&mut update_rng, scale);
                input.body.push_str("\n修订 revision note.\n");
                engine.update_note(id, &input).map(|_| ())
            },
        ));

        for (label, mode, space) in [
            ("search hybrid", SearchMode::Hybrid, None),
            ("search bm25", SearchMode::Bm25, None),
            ("search vector", SearchMode::Vector, None),
            (
                "search hybrid space=uav-mec-rl",
                SearchMode::Hybrid,
                Some("uav-mec-rl"),
            ),
        ] {
            stats.push(measure(label, options.iters, max, |index| {
                let mut query = SearchQuery::new(QUERIES[index % QUERIES.len()]);
                query.mode = mode;
                query.space = space.map(str::to_string);
                query.limit = 10;
                let hits = engine.search(&query)?;
                assert!(!hits.is_empty(), "{label} returned no hits");
                Ok(())
            }));
        }

        stats.push(measure(
            "graph_snapshot space=uav-mec-rl",
            options.iters,
            max,
            |_| engine.graph_snapshot(Some("uav-mec-rl"), 120).map(|_| ()),
        ));
        stats.push(measure(
            "graph_snapshot all spaces",
            options.iters,
            max,
            |_| engine.graph_snapshot(None, 120).map(|_| ()),
        ));
        for hops in [1usize, 2] {
            let label = format!("graph_neighbors {hops}-hop");
            stats.push(measure(&label, options.iters, max, |index| {
                let entity = NEIGHBOR_ENTITIES[index % NEIGHBOR_ENTITIES.len()];
                engine.graph_neighbors(entity, hops, 30).map(|_| ())
            }));
        }
        stats.push(measure(
            "compile_briefing(500, uav-mec-rl)",
            options.iters,
            max,
            |_| engine.compile_briefing(500, Some("uav-mec-rl")).map(|_| ()),
        ));
        stats.push(measure(
            "export_glossary(uav-mec-rl, 180)",
            options.iters,
            max,
            |_| engine.export_glossary(Some("uav-mec-rl"), 180).map(|_| ()),
        ));
        stats.push(measure(
            "recall_memory (default)",
            options.iters,
            max,
            |index| {
                engine
                    .recall_memories(QUERIES[index % QUERIES.len()], None, false, 10)
                    .map(|_| ())
            },
        ));

        let status = engine.status()?;
        reports.push(ScaleReport {
            notes: scale,
            fill_rate,
            entity_count: status.entity_count,
            edge_count: status.edge_count,
            index_mb: dir_size(&home.join("index")) as f64 / (1024.0 * 1024.0),
            fingerprint: fingerprint(&engine)?,
            stats,
        });
    }

    let markdown = render(&options, &reports);
    println!("{markdown}");
    let results_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/kora-perf-bench");
    std::fs::create_dir_all(&results_dir).expect("results dir");
    let out = results_dir.join(format!("results-{}.md", options.label));
    std::fs::write(&out, &markdown).expect("write results");
    eprintln!("results written to {}", out.display());
    drop(engine);
    if !options.keep {
        let _ = std::fs::remove_dir_all(&home);
    }
    Ok(())
}

fn render(options: &Options, reports: &[ScaleReport]) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "## perf_bench [{}] — {} memories, {} samples/op (cap {}s)\n",
        options.label, options.memories, options.iters, options.max_secs
    );
    for report in reports {
        let _ = writeln!(
            out,
            "### {} notes — fill {:.0} notes/s, {} entities, {} edges, index {:.1} MiB, fingerprint `{}`\n",
            report.notes,
            report.fill_rate,
            report.entity_count,
            report.edge_count,
            report.index_mb,
            report.fingerprint
        );
        out.push_str("| operation | n | p50 ms | p95 ms | p99 ms | mean ms |\n");
        out.push_str("| :--- | ---: | ---: | ---: | ---: | ---: |\n");
        for stat in &report.stats {
            let _ = writeln!(
                out,
                "| {} | {} | {:.3} | {:.3} | {:.3} | {:.3} |",
                stat.op, stat.samples, stat.p50, stat.p95, stat.p99, stat.mean
            );
        }
        out.push('\n');
    }
    out
}
