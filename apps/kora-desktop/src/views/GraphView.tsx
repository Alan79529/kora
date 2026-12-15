import { Minus, Plus, RotateCcw } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { errorMessage, type KoraClient } from "../api/client";
import type { GraphEdge, GraphNeighborhood, GraphNode, GraphSnapshot, SpaceSummary } from "../api/types";
import { SpaceFilterBar } from "../components/Sidebar";
import { useI18n } from "../i18n";

const WIDTH = 920;
const HEIGHT = 620;

const KIND_COLOR: Record<string, string> = {
  term: "#4F46E5",
  wikilink: "#0F766E",
  tag: "#B45309",
  cjk: "#BE123C",
};

interface GraphViewProps {
  client: KoraClient;
  space: string | null;
  spaces: SpaceSummary[];
  revision: number;
  onSpaceChange: (space: string | null) => void;
  onOpenNote: (id: string) => void;
  onOpenMemory: (id: string) => void;
}

interface Point {
  x: number;
  y: number;
}

export function GraphView({
  client,
  space,
  spaces,
  revision,
  onSpaceChange,
  onOpenNote,
  onOpenMemory,
}: GraphViewProps) {
  const { t } = useI18n();
  const [snapshot, setSnapshot] = useState<GraphSnapshot>({ nodes: [], edges: [] });
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState<GraphNode | null>(null);
  const [hovered, setHovered] = useState<string | null>(null);
  const [neighborhood, setNeighborhood] = useState<GraphNeighborhood | null>(null);
  const [scale, setScale] = useState(1);
  const [offset, setOffset] = useState({ x: 0, y: 0 });
  const [error, setError] = useState<string | null>(null);
  const drag = useRef<{ x: number; y: number; ox: number; oy: number } | null>(null);

  useEffect(() => {
    let cancelled = false;
    client
      .getGraph({ space: space ?? undefined, max_nodes: 120 })
      .then((next) => {
        if (cancelled) return;
        setSnapshot(next);
        setSelected(null);
        setNeighborhood(null);
        setError(null);
      })
      .catch((caught: unknown) => {
        if (!cancelled) setError(errorMessage(caught));
      });
    return () => {
      cancelled = true;
    };
  }, [client, revision, space]);

  useEffect(() => {
    if (!selected) return;
    let cancelled = false;
    client
      .getGraphNeighbors({ entity: selected.name, hops: 2, limit: 30 })
      .then((next) => {
        if (!cancelled) setNeighborhood(next);
      })
      .catch(() => {
        if (!cancelled) setNeighborhood(null);
      });
    return () => {
      cancelled = true;
    };
  }, [client, selected]);

  const positions = useMemo(() => layoutGraph(snapshot.nodes, snapshot.edges, WIDTH, HEIGHT), [snapshot]);
  const needle = query.trim().toLowerCase();
  const centerX = WIDTH / 2;
  const centerY = HEIGHT / 2;

  function resetView() {
    setScale(1);
    setOffset({ x: 0, y: 0 });
  }

  const linked = new Set<string>();
  if (hovered) {
    linked.add(hovered);
    for (const edge of snapshot.edges) {
      if (edge.src_id === hovered) linked.add(edge.dst_id);
      if (edge.dst_id === hovered) linked.add(edge.src_id);
    }
  }

  const drawerDocs = unique([
    ...(selected?.doc_ids ?? []),
    ...(neighborhood?.doc_ids ?? []),
    ...(neighborhood?.matched.doc_ids ?? []),
  ]);
  const drawerMemories = unique([
    ...(selected?.memory_ids ?? []),
    ...(neighborhood?.memory_ids ?? []),
    ...(neighborhood?.matched.memory_ids ?? []),
  ]);
  const connected = neighborhood?.nodes ?? [];

  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex flex-wrap items-center gap-3 border-b border-line px-5 py-3">
        <h1 className="text-[16px] font-semibold tracking-[-0.02em]">{t("graph.title")}</h1>
        <SpaceFilterBar spaces={spaces} space={space} onSpaceChange={onSpaceChange} />
        <input
          aria-label={t("graph.highlightEntity")}
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          placeholder={t("graph.highlightPlaceholder")}
          className="field ml-auto max-w-[220px]"
        />
        <div className="flex items-center gap-1">
          <button type="button" aria-label={t("graph.zoomOut")} className="btn-quiet px-2" onClick={() => setScale((value) => clamp(value - 0.15, 0.45, 2.4))}>
            <Minus size={14} strokeWidth={1.5} aria-hidden />
          </button>
          <button type="button" aria-label={t("graph.zoomIn")} className="btn-quiet px-2" onClick={() => setScale((value) => clamp(value + 0.15, 0.45, 2.4))}>
            <Plus size={14} strokeWidth={1.5} aria-hidden />
          </button>
          <button type="button" aria-label={t("graph.resetView")} className="btn-quiet px-2" onClick={resetView}>
            <RotateCcw size={14} strokeWidth={1.5} aria-hidden />
          </button>
        </div>
      </div>
      {error && (
        <p role="alert" className="px-5 pt-3 text-[13px] text-amber">
          {error}
        </p>
      )}
      <div className="relative min-h-0 flex-1">
        <svg
          role="img"
          aria-label={t("graph.aria")}
          viewBox={`0 0 ${WIDTH} ${HEIGHT}`}
          className="h-full w-full bg-canvas text-ink"
          onWheel={(event) => {
            event.preventDefault();
            const delta = event.deltaY > 0 ? -0.08 : 0.08;
            setScale((value) => clamp(value + delta, 0.45, 2.4));
          }}
          onPointerDown={(event) => {
            drag.current = { x: event.clientX, y: event.clientY, ox: offset.x, oy: offset.y };
            event.currentTarget.setPointerCapture(event.pointerId);
          }}
          onPointerMove={(event) => {
            if (!drag.current) return;
            setOffset({
              x: drag.current.ox + event.clientX - drag.current.x,
              y: drag.current.oy + event.clientY - drag.current.y,
            });
          }}
          onPointerUp={() => {
            drag.current = null;
          }}
        >
          <g transform={`translate(${offset.x} ${offset.y}) translate(${centerX} ${centerY}) scale(${scale}) translate(${-centerX} ${-centerY})`}>
            {snapshot.edges.map((edge) => {
              const from = positions.get(edge.src_id);
              const to = positions.get(edge.dst_id);
              if (!from || !to) return null;
              const hot = hovered !== null && (edge.src_id === hovered || edge.dst_id === hovered);
              return (
                <line
                  key={`${edge.src_id}-${edge.dst_id}-${edge.relation}`}
                  x1={from.x}
                  y1={from.y}
                  x2={to.x}
                  y2={to.y}
                  stroke={hot ? "var(--color-accent)" : "currentColor"}
                  strokeOpacity={hot ? 0.7 : 0.16}
                  strokeWidth={hot ? 1.6 : 1}
                />
              );
            })}
            {snapshot.nodes.map((node) => {
              const point = positions.get(node.id);
              if (!point) return null;
              const radius = 13 + Math.min(node.mention_count, 14) * 1.4;
              const matches = !needle || node.name.toLowerCase().includes(needle);
              const active = selected?.id === node.id || hovered === node.id;
              return (
                <g
                  key={node.id}
                  transform={`translate(${point.x} ${point.y})`}
                  opacity={matches ? 1 : 0.22}
                  onPointerDown={(event) => event.stopPropagation()}
                  onClick={() => setSelected(node)}
                  onMouseEnter={() => setHovered(node.id)}
                  onMouseLeave={() => setHovered((current) => (current === node.id ? null : current))}
                  style={{ cursor: "pointer" }}
                >
                  {(active || (needle && matches)) && (
                    <circle r={radius + 5} fill="none" stroke="var(--color-accent)" strokeWidth={active ? 2 : 1.25} />
                  )}
                  <circle r={radius} fill={kindColor(node.kind)} />
                  <text x={radius + 8} y={4} fontSize="12" fill="currentColor">
                    {node.name}
                  </text>
                </g>
              );
            })}
          </g>
        </svg>
        {snapshot.nodes.length === 0 && !error && (
          <p className="pointer-events-none absolute inset-0 grid place-items-center text-[13px] text-muted">
            {t("graph.empty")}
          </p>
        )}
        <ul className="absolute bottom-3 left-4 flex gap-3 text-[11px] text-muted">
          {Object.entries(KIND_COLOR).map(([kind, color]) => (
            <li key={kind} className="flex items-center gap-1.5">
              <span className="h-2 w-2 rounded-full" style={{ background: color }} />
              {kind}
            </li>
          ))}
        </ul>
        {selected && (
          <aside className="absolute inset-y-3 right-3 flex w-[280px] flex-col overflow-hidden rounded-2xl border border-line bg-card shadow-[0_12px_40px_rgba(15,23,42,0.08)]">
            <div className="border-b border-line px-4 py-3">
              <div className="flex items-start justify-between gap-2">
                <div>
                  <h2 className="text-[15px] font-semibold">{selected.name}</h2>
                  <p className="mt-1 text-[12px] text-muted">
                    {t("graph.mentions", { kind: selected.kind, count: selected.mention_count })}
                  </p>
                </div>
                <button type="button" className="text-[12px] text-muted" onClick={() => setSelected(null)}>
                  {t("common.close")}
                </button>
              </div>
            </div>
            <div className="min-h-0 flex-1 overflow-y-auto px-4 py-3 text-[13px]">
              <DrawerList title={t("graph.connected")}>
                {connected.length === 0 && <p className="text-muted">{t("graph.noNeighbors")}</p>}
                {connected.map((node) => (
                  <button key={node.id} type="button" className="block py-0.5 text-left text-accent" onClick={() => setSelected(node)}>
                    {node.name}
                  </button>
                ))}
              </DrawerList>
              <DrawerList title={t("graph.notes")}>
                {drawerDocs.length === 0 && <p className="text-muted">{t("graph.noNotes")}</p>}
                {drawerDocs.map((id) => (
                  <button key={id} type="button" className="block py-0.5 text-left text-accent" onClick={() => onOpenNote(id)}>
                    {id}
                  </button>
                ))}
              </DrawerList>
              <DrawerList title={t("graph.memories")}>
                {drawerMemories.length === 0 && <p className="text-muted">{t("graph.noMemories")}</p>}
                {drawerMemories.map((id) => (
                  <button key={id} type="button" className="block py-0.5 text-left text-accent" onClick={() => onOpenMemory(id)}>
                    {id}
                  </button>
                ))}
              </DrawerList>
            </div>
          </aside>
        )}
      </div>
      <span className="sr-only">{hovered && linked.size > 0 ? t("graph.neighborsHighlighted") : ""}</span>
    </div>
  );
}

function DrawerList({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="mb-4">
      <h3 className="mb-1 text-[11px] font-semibold uppercase tracking-[0.08em] text-muted">{title}</h3>
      {children}
    </section>
  );
}

function kindColor(kind: string): string {
  return KIND_COLOR[kind] ?? "#64748B";
}

function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}

function unique(values: string[]): string[] {
  return [...new Set(values.filter(Boolean))];
}

function hashString(value: string): number {
  let hash = 2166136261;
  for (let index = 0; index < value.length; index += 1) {
    hash ^= value.charCodeAt(index);
    hash = Math.imul(hash, 16777619);
  }
  return hash >>> 0;
}

export function layoutGraph(nodes: GraphNode[], edges: GraphEdge[], width: number, height: number): Map<string, Point> {
  const positions = new Map<string, Point>();
  nodes.forEach((node, index) => {
    const angle = (index / Math.max(nodes.length, 1)) * Math.PI * 2;
    const jitter = (hashString(node.id) % 100) / 100;
    const radius = Math.min(width, height) * (0.26 + jitter * 0.08);
    positions.set(node.id, {
      x: width / 2 + Math.cos(angle) * radius,
      y: height / 2 + Math.sin(angle) * radius,
    });
  });
  const iterations = 64;
  for (let step = 0; step < iterations; step += 1) {
    const displacement = new Map(nodes.map((node) => [node.id, { x: 0, y: 0 }]));
    for (let left = 0; left < nodes.length; left += 1) {
      for (let right = left + 1; right < nodes.length; right += 1) {
        const a = positions.get(nodes[left].id);
        const b = positions.get(nodes[right].id);
        const da = displacement.get(nodes[left].id);
        const db = displacement.get(nodes[right].id);
        if (!a || !b || !da || !db) continue;
        let dx = a.x - b.x;
        let dy = a.y - b.y;
        const distance = Math.hypot(dx, dy) || 0.01;
        const force = 1600 / (distance * distance);
        dx /= distance;
        dy /= distance;
        da.x += dx * force;
        da.y += dy * force;
        db.x -= dx * force;
        db.y -= dy * force;
      }
    }
    for (const edge of edges) {
      const a = positions.get(edge.src_id);
      const b = positions.get(edge.dst_id);
      const da = displacement.get(edge.src_id);
      const db = displacement.get(edge.dst_id);
      if (!a || !b || !da || !db) continue;
      const dx = b.x - a.x;
      const dy = b.y - a.y;
      const distance = Math.hypot(dx, dy) || 0.01;
      const force = (distance - 150) * 0.045 * Math.max(edge.weight, 0.4);
      da.x += (dx / distance) * force;
      da.y += (dy / distance) * force;
      db.x -= (dx / distance) * force;
      db.y -= (dy / distance) * force;
    }
    const cooling = 1 - step / iterations;
    for (const node of nodes) {
      const point = positions.get(node.id);
      const delta = displacement.get(node.id);
      if (!point || !delta) continue;
      delta.x += (width / 2 - point.x) * 0.02;
      delta.y += (height / 2 - point.y) * 0.02;
      const magnitude = Math.hypot(delta.x, delta.y) || 1;
      const limit = 14 * cooling;
      point.x = clamp(point.x + (delta.x / magnitude) * Math.min(magnitude, limit), 40, width - 40);
      point.y = clamp(point.y + (delta.y / magnitude) * Math.min(magnitude, limit), 36, height - 36);
    }
  }
  return positions;
}
