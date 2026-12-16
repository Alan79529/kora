import { Minus, Plus, RotateCcw, SlidersHorizontal } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type PointerEvent as ReactPointerEvent, type ReactNode } from "react";
import { errorMessage, type KoraClient } from "../api/client";
import type { GraphEdge, GraphNeighborhood, GraphNode, GraphRebuildReport, GraphSnapshot, SpaceSummary } from "../api/types";
import { SpaceFilterBar } from "../components/Sidebar";
import { useI18n } from "../i18n";

const WIDTH = 1200;
const HEIGHT = 760;
const GOLDEN_ANGLE = Math.PI * (3 - Math.sqrt(5));
const ENTITY_KINDS = ["wikilink", "tag", "cjk", "term"] as const;
const GRAPH_KINDS = ["note", "wikilink", "tag", "cjk", "term"] as const;

type GraphKind = (typeof GRAPH_KINDS)[number];
type KindFilter = Record<GraphKind, boolean>;

const DEFAULT_KINDS: KindFilter = {
  note: true,
  wikilink: true,
  tag: true,
  cjk: true,
  term: true,
};

const KIND_COLOR: Record<GraphKind, string> = {
  note: "#334155",
  wikilink: "#0F766E",
  tag: "#D97706",
  cjk: "#E11D48",
  term: "var(--color-accent)",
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

interface LabelBox {
  x: number;
  y: number;
  w: number;
  h: number;
}

type DragState =
  | { type: "pan"; pointerId: number; x: number; y: number; ox: number; oy: number }
  | { type: "node"; pointerId: number; id: string; x: number; y: number; orig: Point; moved: boolean };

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
  const svgRef = useRef<SVGSVGElement>(null);
  const dragRef = useRef<DragState | null>(null);
  const skipClickRef = useRef(false);

  const [snapshot, setSnapshot] = useState<GraphSnapshot>({ nodes: [], edges: [] });
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState<GraphNode | null>(null);
  const [hovered, setHovered] = useState<string | null>(null);
  const [neighborhood, setNeighborhood] = useState<GraphNeighborhood | null>(null);
  const [scale, setScale] = useState(1);
  const [offset, setOffset] = useState({ x: 0, y: 0 });
  const [error, setError] = useState<string | null>(null);
  const [showKinds, setShowKinds] = useState<KindFilter>(DEFAULT_KINDS);
  const [maxNodes, setMaxNodes] = useState(60);
  const [minMentions, setMinMentions] = useState(1);
  const [spacing, setSpacing] = useState(1.15);
  const [filtersOpen, setFiltersOpen] = useState(false);
  const [draggedPositions, setDraggedPositions] = useState<Record<string, Point>>({});
  const [reloadKey, setReloadKey] = useState(0);
  const [rebuild, setRebuild] = useState<GraphRebuildReport | null>(null);
  const [rebuilding, setRebuilding] = useState(false);
  const [hintDismissed, setHintDismissed] = useState(false);

  const anyKindEnabled = GRAPH_KINDS.some((kind) => showKinds[kind]);

  useEffect(() => {
    if (!anyKindEnabled) {
      setSnapshot({ nodes: [], edges: [] });
      setSelected(null);
      setNeighborhood(null);
      setError(null);
      return;
    }
    let cancelled = false;
    const kinds = ENTITY_KINDS.filter((kind) => showKinds[kind]);
    client
      .getGraph({
        space: space ?? undefined,
        max_nodes: maxNodes,
        include_notes: showKinds.note,
        min_mentions: minMentions,
        kinds,
      })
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
  }, [anyKindEnabled, client, maxNodes, minMentions, reloadKey, revision, showKinds, space]);

  useEffect(() => {
    if (!selected || selected.kind === "note") {
      setNeighborhood(null);
      return;
    }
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

  const nodeIdentity = useMemo(
    () => snapshot.nodes.map((node) => node.id).sort().join("\0"),
    [snapshot.nodes],
  );

  useEffect(() => {
    setDraggedPositions({});
  }, [nodeIdentity, spacing]);

  const layout = useMemo(
    () => layoutGraph(snapshot.nodes, snapshot.edges, WIDTH, HEIGHT, spacing),
    [snapshot.edges, snapshot.nodes, spacing],
  );

  const positions = useMemo(() => {
    const next = new Map(layout);
    for (const [id, point] of Object.entries(draggedPositions)) {
      if (next.has(id)) next.set(id, point);
    }
    return next;
  }, [draggedPositions, layout]);

  const degrees = useMemo(() => degreeMap(snapshot.nodes, snapshot.edges), [snapshot.edges, snapshot.nodes]);
  const nodesById = useMemo(() => new Map(snapshot.nodes.map((node) => [node.id, node])), [snapshot.nodes]);
  const needle = query.trim().toLowerCase();
  const focusId = hovered ?? selected?.id ?? null;
  const linkedIds = useMemo(() => hopSet(focusId, snapshot.edges), [focusId, snapshot.edges]);

  const visibleLabels = useMemo(
    () =>
      computeVisibleLabels({
        nodes: snapshot.nodes,
        edges: snapshot.edges,
        positions,
        degrees,
        hovered,
        selectedId: selected?.id ?? null,
        needle,
        scale,
      }),
    [degrees, hovered, needle, positions, scale, selected?.id, snapshot.edges, snapshot.nodes],
  );

  const centerX = WIDTH / 2;
  const centerY = HEIGHT / 2;

  function resetView() {
    setScale(1);
    setOffset({ x: 0, y: 0 });
  }

  function toggleKind(kind: GraphKind) {
    setShowKinds((current) => ({ ...current, [kind]: !current[kind] }));
  }

  async function rebuildGraph() {
    if (rebuilding) return;
    setRebuilding(true);
    setError(null);
    try {
      const report = await client.rebuildGraph();
      setRebuild(report);
      setReloadKey((value) => value + 1);
    } catch (caught: unknown) {
      setError(errorMessage(caught));
    } finally {
      setRebuilding(false);
    }
  }

  function selectNode(node: GraphNode) {
    setSelected(node);
  }

  function onCanvasPointerDown(event: ReactPointerEvent<SVGSVGElement>) {
    if (event.button !== 0) return;
    dragRef.current = {
      type: "pan",
      pointerId: event.pointerId,
      x: event.clientX,
      y: event.clientY,
      ox: offset.x,
      oy: offset.y,
    };
    try {
      event.currentTarget.setPointerCapture(event.pointerId);
    } catch {
      // jsdom may not implement pointer capture.
    }
  }

  function onNodePointerDown(event: ReactPointerEvent<SVGGElement>, node: GraphNode) {
    if (event.button !== 0) return;
    event.stopPropagation();
    const point = positions.get(node.id);
    if (!point) return;
    skipClickRef.current = false;
    dragRef.current = {
      type: "node",
      pointerId: event.pointerId,
      id: node.id,
      x: event.clientX,
      y: event.clientY,
      orig: point,
      moved: false,
    };
    try {
      svgRef.current?.setPointerCapture(event.pointerId);
    } catch {
      // jsdom may not implement pointer capture.
    }
  }

  function onCanvasPointerMove(event: ReactPointerEvent<SVGSVGElement>) {
    const drag = dragRef.current;
    if (!drag || drag.pointerId !== event.pointerId) return;
    const svg = svgRef.current;
    if (!svg) return;
    if (drag.type === "pan") {
      const delta = viewDelta(svg, event.clientX - drag.x, event.clientY - drag.y);
      setOffset({ x: drag.ox + delta.x, y: drag.oy + delta.y });
      return;
    }
    const dist = Math.hypot(event.clientX - drag.x, event.clientY - drag.y);
    if (dist > 4) drag.moved = true;
    if (!drag.moved) return;
    skipClickRef.current = true;
    const delta = pointerDeltaToGraph(svg, event.clientX - drag.x, event.clientY - drag.y, scale);
    setDraggedPositions((current) => ({
      ...current,
      [drag.id]: { x: drag.orig.x + delta.x, y: drag.orig.y + delta.y },
    }));
  }

  function onCanvasPointerUp(event: ReactPointerEvent<SVGSVGElement>) {
    const drag = dragRef.current;
    if (!drag || drag.pointerId !== event.pointerId) return;
    dragRef.current = null;
    try {
      event.currentTarget.releasePointerCapture(event.pointerId);
    } catch {
      // Capture may already have been released in jsdom.
    }
  }

  const drawerDocs = unique([
    ...(selected?.kind === "note" ? [] : (selected?.doc_ids ?? [])),
    ...(neighborhood?.doc_ids ?? []),
    ...(neighborhood?.matched.doc_ids ?? []),
  ]);
  const drawerMemories = unique([
    ...(selected?.memory_ids ?? []),
    ...(neighborhood?.memory_ids ?? []),
    ...(neighborhood?.matched.memory_ids ?? []),
  ]);
  const connected = selected
    ? uniqueNodes([
        ...snapshotNeighbors(selected.id, snapshot.nodes, snapshot.edges),
        ...(selected.kind === "note" ? [] : (neighborhood?.nodes ?? [])),
      ])
    : [];

  const noteDocId = selected?.kind === "note" ? selected.doc_ids[0] : undefined;
  const showAllSpacesHint =
    !hintDismissed && space === null && spaces.length > 1 && snapshot.nodes.length >= maxNodes;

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
          <button
            type="button"
            aria-label={t("graph.filters")}
            aria-expanded={filtersOpen}
            aria-haspopup="dialog"
            className="btn-quiet px-2"
            onClick={() => setFiltersOpen((open) => !open)}
          >
            <SlidersHorizontal size={14} strokeWidth={1.5} aria-hidden />
          </button>
          <button type="button" aria-label={t("graph.zoomOut")} className="btn-quiet px-2" onClick={() => setScale((value) => clamp(value - 0.15, 0.4, 3))}>
            <Minus size={14} strokeWidth={1.5} aria-hidden />
          </button>
          <button type="button" aria-label={t("graph.zoomIn")} className="btn-quiet px-2" onClick={() => setScale((value) => clamp(value + 0.15, 0.4, 3))}>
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
      <div className="relative min-h-0 flex-1 overflow-hidden">
        <svg
          ref={svgRef}
          role="img"
          aria-label={t("graph.aria")}
          viewBox={`0 0 ${WIDTH} ${HEIGHT}`}
          className="h-full w-full cursor-grab touch-none bg-canvas text-ink select-none"
          onWheel={(event) => {
            event.preventDefault();
            const delta = event.deltaY > 0 ? -0.08 : 0.08;
            setScale((value) => clamp(value + delta, 0.4, 3));
          }}
          onPointerDown={onCanvasPointerDown}
          onPointerMove={onCanvasPointerMove}
          onPointerUp={onCanvasPointerUp}
          onPointerCancel={onCanvasPointerUp}
        >
          <g transform={`translate(${offset.x} ${offset.y}) translate(${centerX} ${centerY}) scale(${scale}) translate(${-centerX} ${-centerY})`}>
            {snapshot.edges.map((edge) => {
              const from = positions.get(edge.src_id);
              const to = positions.get(edge.dst_id);
              if (!from || !to) return null;
              const incident = focusId !== null && (edge.src_id === focusId || edge.dst_id === focusId);
              return (
                <line
                  key={`${edge.src_id}-${edge.dst_id}-${edge.relation}`}
                  x1={from.x}
                  y1={from.y}
                  x2={to.x}
                  y2={to.y}
                  stroke={incident ? "var(--color-accent)" : "currentColor"}
                  strokeOpacity={incident ? 0.75 : focusId ? 0.04 : 0.11}
                  strokeWidth={incident ? 1.6 : edge.relation === "mentions" ? 0.85 : 1}
                />
              );
            })}
            {snapshot.nodes.map((node) => {
              const point = positions.get(node.id);
              if (!point) return null;
              const kind = asGraphKind(node.kind);
              const radius = nodeRadius(node, degrees.get(node.id) ?? 0);
              const matches = !needle || node.name.toLowerCase().includes(needle);
              const active = selected?.id === node.id || hovered === node.id;
              const opacity = nodeOpacity(Boolean(needle), matches, focusId, linkedIds.has(node.id));
              const showRing = active || Boolean(needle && matches);
              return (
                <g
                  key={node.id}
                  transform={`translate(${point.x} ${point.y})`}
                  opacity={opacity}
                  onPointerDown={(event) => onNodePointerDown(event, node)}
                  onClick={() => {
                    if (skipClickRef.current) {
                      skipClickRef.current = false;
                      return;
                    }
                    selectNode(node);
                  }}
                  onMouseEnter={() => setHovered(node.id)}
                  onMouseLeave={() => setHovered((current) => (current === node.id ? null : current))}
                  style={{ cursor: "pointer" }}
                >
                  {showRing && (
                    <circle r={radius + 3.2} fill="none" stroke="var(--color-accent)" strokeWidth={active ? 1.5 : 1.1} />
                  )}
                  {kind === "note" ? (
                    <circle
                      data-kind="note"
                      r={radius}
                      className="fill-[#334155] dark:fill-[#cbd5e1]"
                      stroke="#94a3b8"
                      strokeWidth={1.8}
                    />
                  ) : (
                    <circle data-kind={kind} r={radius} fill={KIND_COLOR[kind]} />
                  )}
                </g>
              );
            })}
            {snapshot.nodes.map((node) => {
              if (!visibleLabels.has(node.id)) return null;
              const point = positions.get(node.id);
              if (!point) return null;
              const radius = nodeRadius(node, degrees.get(node.id) ?? 0);
              const matches = !needle || node.name.toLowerCase().includes(needle);
              const opacity = nodeOpacity(Boolean(needle), matches, focusId, linkedIds.has(node.id));
              return (
                <text
                  key={`label-${node.id}`}
                  x={point.x}
                  y={point.y + radius + 12}
                  textAnchor="middle"
                  fontSize={11 / Math.sqrt(Math.max(scale, 0.4))}
                  fill="currentColor"
                  stroke="var(--color-canvas)"
                  strokeWidth={3 / Math.sqrt(Math.max(scale, 0.4))}
                  paintOrder="stroke"
                  opacity={opacity}
                  style={{ cursor: "pointer", paintOrder: "stroke fill" }}
                  onPointerDown={(event) => onNodePointerDown(event, node)}
                  onClick={() => {
                    if (skipClickRef.current) {
                      skipClickRef.current = false;
                      return;
                    }
                    selectNode(node);
                  }}
                  onMouseEnter={() => setHovered(node.id)}
                  onMouseLeave={() => setHovered((current) => (current === node.id ? null : current))}
                >
                  {truncateLabel(node.name)}
                </text>
              );
            })}
          </g>
        </svg>
        {snapshot.nodes.length === 0 && !error && (
          <p className="pointer-events-none absolute inset-0 grid place-items-center text-[13px] text-muted">
            {t("graph.empty")}
          </p>
        )}
        {showAllSpacesHint && (
          <p
            data-testid="graph-space-hint"
            className="absolute top-3 left-4 z-10 flex max-w-[320px] items-start gap-2 rounded-full border border-line bg-card/95 px-3 py-1.5 text-[11px] leading-4 text-muted shadow-[0_8px_24px_rgba(15,23,42,0.06)]"
          >
            <span>{t("graph.allSpacesTruncated", { max: maxNodes })}</span>
            <button
              type="button"
              className="shrink-0 text-[12px] text-ink"
              aria-label={t("common.close")}
              onClick={() => setHintDismissed(true)}
            >
              ×
            </button>
          </p>
        )}
        {filtersOpen && (
          <div
            role="dialog"
            aria-label={t("graph.filters")}
            className="absolute top-3 right-3 z-20 w-[272px] rounded-2xl border border-line bg-card p-3.5 shadow-[0_12px_40px_rgba(15,23,42,0.08)]"
          >
            <div className="flex flex-col gap-1.5">
              {GRAPH_KINDS.map((kind) => (
                <button
                  key={kind}
                  type="button"
                  aria-pressed={showKinds[kind]}
                  onClick={() => toggleKind(kind)}
                  className={`flex items-center gap-2 rounded-lg px-2 py-1.5 text-left text-[12.5px] ${
                    showKinds[kind] ? "bg-canvas text-ink" : "text-muted"
                  }`}
                >
                  <span className="h-2 w-2 rounded-full" style={{ background: KIND_COLOR[kind] }} />
                  {t(`graph.kinds.${kind}`)}
                </button>
              ))}
            </div>
            <label className="mt-3 block">
              <span className="mb-1 flex items-center justify-between text-[11px] font-semibold tracking-[0.04em] text-muted uppercase">
                {t("graph.maxNodes")}
                <span className="font-mono text-ink normal-case">{maxNodes}</span>
              </span>
              <input
                type="range"
                min={20}
                max={150}
                value={maxNodes}
                aria-label={t("graph.maxNodes")}
                className="w-full accent-[var(--color-accent)]"
                onChange={(event) => setMaxNodes(clamp(Number(event.target.value), 20, 150))}
              />
            </label>
            <label className="mt-2 block">
              <span className="mb-1 flex items-center justify-between text-[11px] font-semibold tracking-[0.04em] text-muted uppercase">
                {t("graph.minMentions")}
                <span className="font-mono text-ink normal-case">{minMentions}</span>
              </span>
              <input
                type="range"
                min={1}
                max={8}
                value={minMentions}
                aria-label={t("graph.minMentions")}
                className="w-full accent-[var(--color-accent)]"
                onChange={(event) => setMinMentions(clamp(Number(event.target.value), 1, 8))}
              />
            </label>
            <label className="mt-2 block">
              <span className="mb-1 flex items-center justify-between text-[11px] font-semibold tracking-[0.04em] text-muted uppercase">
                {t("graph.spacing")}
                <span className="font-mono text-ink normal-case">{spacing.toFixed(1)}</span>
              </span>
              <input
                type="range"
                min={0.7}
                max={1.8}
                step={0.1}
                value={spacing}
                aria-label={t("graph.spacing")}
                className="w-full accent-[var(--color-accent)]"
                onChange={(event) => setSpacing(clamp(Number(event.target.value), 0.7, 1.8))}
              />
            </label>
            <button type="button" className="btn-primary mt-3 w-full justify-center" disabled={rebuilding} onClick={() => void rebuildGraph()}>
              {rebuilding ? t("graph.rebuilding") : t("graph.rebuild")}
            </button>
            {rebuild && (
              <p role="status" className="mt-2 text-center text-[12px] text-muted">
                {t("graph.rebuilt", {
                  notes: rebuild.notes_indexed,
                  entities: rebuild.entity_count,
                  edges: rebuild.edge_count,
                })}
              </p>
            )}
          </div>
        )}
        <ul className="absolute bottom-3 left-4 z-10 flex flex-wrap gap-2 text-[11px] text-muted">
          {GRAPH_KINDS.map((kind) => (
            <li key={kind}>
              <button
                type="button"
                aria-pressed={showKinds[kind]}
                onClick={() => toggleKind(kind)}
                className={`flex items-center gap-1.5 rounded-full border border-line bg-card px-2 py-1 ${
                  showKinds[kind] ? "opacity-100" : "opacity-40"
                }`}
              >
                <span className="h-2 w-2 rounded-full" style={{ background: KIND_COLOR[kind] }} />
                {t(`graph.kinds.${kind}`)}
              </button>
            </li>
          ))}
        </ul>
        {selected && (
          <aside className="absolute inset-y-3 right-3 z-10 flex w-[280px] flex-col overflow-hidden rounded-2xl border border-line bg-card shadow-[0_12px_40px_rgba(15,23,42,0.08)]">
            <div className="border-b border-line px-4 py-3">
              <div className="flex items-start justify-between gap-2">
                <div>
                  <h2 className="text-[15px] font-semibold">{selected.name}</h2>
                  <p className="mt-1 text-[12px] text-muted">
                    {t("graph.mentions", {
                      kind: t(`graph.kinds.${asGraphKind(selected.kind)}`),
                      count: selected.mention_count,
                    })}
                  </p>
                </div>
                <button type="button" className="text-[12px] text-muted" onClick={() => setSelected(null)}>
                  {t("common.close")}
                </button>
              </div>
              {noteDocId && (
                <button type="button" className="btn-primary mt-3 w-full justify-center" onClick={() => onOpenNote(noteDocId)}>
                  {t("graph.openNote")}
                </button>
              )}
            </div>
            <div className="min-h-0 flex-1 overflow-y-auto px-4 py-3 text-[13px]">
              <DrawerList title={t("graph.connected")}>
                {connected.length === 0 && <p className="text-muted">{t("graph.noNeighbors")}</p>}
                {connected.map((node) => (
                  <button
                    key={node.id}
                    type="button"
                    className="block py-0.5 text-left text-accent"
                    onClick={() => selectNode(nodesById.get(node.id) ?? node)}
                  >
                    {node.name}
                  </button>
                ))}
              </DrawerList>
              {selected.kind !== "note" && (
                <>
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
                </>
              )}
            </div>
          </aside>
        )}
      </div>
      <span className="sr-only">{focusId && linkedIds.size > 1 ? t("graph.neighborsHighlighted") : ""}</span>
    </div>
  );
}

function DrawerList({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="mb-4">
      <h3 className="mb-1 text-[11px] font-semibold tracking-[0.08em] text-muted uppercase">{title}</h3>
      {children}
    </section>
  );
}

function asGraphKind(kind: string): GraphKind {
  return (GRAPH_KINDS as readonly string[]).includes(kind) ? (kind as GraphKind) : "term";
}

function nodeRadius(node: GraphNode, degree: number): number {
  if (node.kind === "note") {
    return 6.5 + Math.min(degree, 8) * 0.45;
  }
  return 4.2 + Math.min(node.mention_count, 12) * 0.48;
}

function nodeOpacity(hasNeedle: boolean, matches: boolean, focusId: string | null, linked: boolean): number {
  if (hasNeedle) return matches ? 1 : 0.16;
  if (focusId) return linked ? 1 : 0.14;
  return 1;
}

function truncateLabel(name: string): string {
  return name.length > 22 ? `${name.slice(0, 22)}…` : name;
}

function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}

function unique(values: string[]): string[] {
  return [...new Set(values.filter(Boolean))];
}

function uniqueNodes(nodes: GraphNode[]): GraphNode[] {
  const seen = new Set<string>();
  const next: GraphNode[] = [];
  for (const node of nodes) {
    if (seen.has(node.id)) continue;
    seen.add(node.id);
    next.push(node);
  }
  return next;
}

function snapshotNeighbors(id: string, nodes: GraphNode[], edges: GraphEdge[]): GraphNode[] {
  const linked = hopSet(id, edges);
  linked.delete(id);
  return nodes.filter((node) => linked.has(node.id));
}

function hopSet(focusId: string | null | undefined, edges: GraphEdge[]): Set<string> {
  const linked = new Set<string>();
  if (!focusId) return linked;
  linked.add(focusId);
  for (const edge of edges) {
    if (edge.src_id === focusId) linked.add(edge.dst_id);
    if (edge.dst_id === focusId) linked.add(edge.src_id);
  }
  return linked;
}

function degreeMap(nodes: GraphNode[], edges: GraphEdge[]): Map<string, number> {
  const degrees = new Map(nodes.map((node) => [node.id, 0]));
  for (const edge of edges) {
    degrees.set(edge.src_id, (degrees.get(edge.src_id) ?? 0) + 1);
    degrees.set(edge.dst_id, (degrees.get(edge.dst_id) ?? 0) + 1);
  }
  return degrees;
}

function hashString(value: string): number {
  let hash = 2166136261;
  for (let index = 0; index < value.length; index += 1) {
    hash ^= value.charCodeAt(index);
    hash = Math.imul(hash, 16777619);
  }
  return hash >>> 0;
}

function viewDelta(svg: SVGSVGElement, dx: number, dy: number): Point {
  const rect = svg.getBoundingClientRect();
  const sx = rect.width > 0 ? WIDTH / rect.width : 1;
  const sy = rect.height > 0 ? HEIGHT / rect.height : 1;
  return { x: dx * sx, y: dy * sy };
}

function pointerDeltaToGraph(svg: SVGSVGElement, dx: number, dy: number, scale: number): Point {
  const delta = viewDelta(svg, dx, dy);
  const safe = Math.max(scale, 0.4);
  return { x: delta.x / safe, y: delta.y / safe };
}

function labelCap(scale: number): number {
  if (scale < 0.85) return 14;
  if (scale < 1.3) return 28;
  return 65;
}

function importance(node: GraphNode, degree: number): number {
  return (node.kind === "note" ? 1 : 0) + degree + node.mention_count;
}

function boxesOverlap(a: LabelBox, b: LabelBox): boolean {
  return a.x < b.x + b.w && a.x + a.w > b.x && a.y < b.y + b.h && a.y + a.h > b.y;
}

function labelBox(node: GraphNode, point: Point, radius: number, scale: number): LabelBox {
  const w = (Math.min(node.name.length, 22) * 6.8 + 14) / Math.max(scale, 0.4);
  const h = 16 / Math.max(scale, 0.4);
  return { x: point.x - w / 2, y: point.y + radius + 12 - h, w, h };
}

function computeVisibleLabels(input: {
  nodes: GraphNode[];
  edges: GraphEdge[];
  positions: Map<string, Point>;
  degrees: Map<string, number>;
  hovered: string | null;
  selectedId: string | null;
  needle: string;
  scale: number;
}): Set<string> {
  const visible = new Set<string>();
  const accepted: LabelBox[] = [];
  const { nodes, edges, positions, degrees, hovered, selectedId, needle, scale } = input;

  const priority: string[] = [];
  const pushPriority = (id: string | null | undefined) => {
    if (!id || visible.has(id) || !positions.has(id)) return;
    if (!nodes.some((node) => node.id === id)) return;
    priority.push(id);
    visible.add(id);
  };
  pushPriority(hovered);
  pushPriority(selectedId);
  if (needle) {
    for (const node of nodes) {
      if (node.name.toLowerCase().includes(needle)) pushPriority(node.id);
    }
  }
  const neighborIds = new Set<string>();
  for (const source of [hovered, selectedId]) {
    if (!source) continue;
    for (const id of hopSet(source, edges)) {
      if (id !== source) neighborIds.add(id);
    }
  }
  const rankedNeighbors = [...neighborIds]
    .map((id) => nodes.find((node) => node.id === id))
    .filter((node): node is GraphNode => Boolean(node))
    .sort((left, right) => importance(right, degrees.get(right.id) ?? 0) - importance(left, degrees.get(left.id) ?? 0))
    .slice(0, 12);
  for (const node of rankedNeighbors) pushPriority(node.id);

  const addBox = (id: string) => {
    const node = nodes.find((item) => item.id === id);
    const point = positions.get(id);
    if (!node || !point) return;
    accepted.push(labelBox(node, point, nodeRadius(node, degrees.get(id) ?? 0), scale));
  };
  for (const id of priority) addBox(id);

  const cap = labelCap(scale);
  const remaining = nodes
    .filter((node) => !visible.has(node.id))
    .sort((left, right) => importance(right, degrees.get(right.id) ?? 0) - importance(left, degrees.get(left.id) ?? 0));
  for (const node of remaining) {
    if (visible.size >= cap) break;
    const point = positions.get(node.id);
    if (!point) continue;
    const box = labelBox(node, point, nodeRadius(node, degrees.get(node.id) ?? 0), scale);
    if (accepted.some((existing) => boxesOverlap(existing, box))) continue;
    accepted.push(box);
    visible.add(node.id);
  }
  return visible;
}

export function layoutGraph(
  nodes: GraphNode[],
  edges: GraphEdge[],
  width: number,
  height: number,
  spacing = 1.15,
): Map<string, Point> {
  const positions = new Map<string, Point>();
  if (nodes.length === 0) return positions;
  const cx = width / 2;
  const cy = height / 2;
  const spread = Math.min(width, height) * 0.42;
  const ordered = [...nodes].sort((left, right) => left.id.localeCompare(right.id));
  ordered.forEach((node, index) => {
    const seed = hashString(node.id);
    const angle = index * GOLDEN_ANGLE + ((seed % 1000) / 1000) * 0.14;
    const radius = spread * Math.sqrt((index + 0.5) / ordered.length);
    positions.set(node.id, {
      x: cx + Math.cos(angle) * radius,
      y: cy + Math.sin(angle) * radius,
    });
  });

  const repulsion = 5200 * spacing * spacing;
  const restLen = 105 * spacing;
  const minDist = 32 * spacing;
  const iterations = 102;
  const marginX = 48;
  const marginY = 40;

  for (let step = 0; step < iterations; step += 1) {
    const displacement = new Map(ordered.map((node) => [node.id, { x: 0, y: 0 }]));
    for (let left = 0; left < ordered.length; left += 1) {
      for (let right = left + 1; right < ordered.length; right += 1) {
        const a = positions.get(ordered[left].id);
        const b = positions.get(ordered[right].id);
        const da = displacement.get(ordered[left].id);
        const db = displacement.get(ordered[right].id);
        if (!a || !b || !da || !db) continue;
        let dx = a.x - b.x;
        let dy = a.y - b.y;
        const distance = Math.hypot(dx, dy) || 0.01;
        const force = repulsion / (distance * distance);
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
      const force = (distance - restLen) * 0.05 * Math.max(edge.weight, 0.4);
      da.x += (dx / distance) * force;
      da.y += (dy / distance) * force;
      db.x -= (dx / distance) * force;
      db.y -= (dy / distance) * force;
    }
    const cooling = 1 - step / iterations;
    for (const node of ordered) {
      const point = positions.get(node.id);
      const delta = displacement.get(node.id);
      if (!point || !delta) continue;
      delta.x += (cx - point.x) * 0.018;
      delta.y += (cy - point.y) * 0.018;
      const magnitude = Math.hypot(delta.x, delta.y) || 1;
      const limit = 16 * cooling + 0.4;
      point.x += (delta.x / magnitude) * Math.min(magnitude, limit);
      point.y += (delta.y / magnitude) * Math.min(magnitude, limit);
    }
    for (let left = 0; left < ordered.length; left += 1) {
      for (let right = left + 1; right < ordered.length; right += 1) {
        const a = positions.get(ordered[left].id);
        const b = positions.get(ordered[right].id);
        if (!a || !b) continue;
        let dx = a.x - b.x;
        let dy = a.y - b.y;
        let distance = Math.hypot(dx, dy);
        if (distance < 1e-6) {
          dx = 0.01;
          dy = 0;
          distance = 0.01;
        }
        if (distance >= minDist) continue;
        const push = (minDist - distance) / 2;
        dx /= distance;
        dy /= distance;
        a.x += dx * push;
        a.y += dy * push;
        b.x -= dx * push;
        b.y -= dy * push;
      }
    }
    for (const node of ordered) {
      const point = positions.get(node.id);
      if (!point) continue;
      point.x = clamp(point.x, marginX, width - marginX);
      point.y = clamp(point.y, marginY, height - marginY);
    }
  }
  return positions;
}
