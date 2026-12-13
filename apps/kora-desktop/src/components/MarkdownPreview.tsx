import { useMemo, type ReactNode } from "react";

interface MarkdownPreviewProps {
  markdown: string;
  onWikilink: (target: string) => void;
}

type Block =
  | { type: "heading"; level: 1 | 2 | 3; text: string }
  | { type: "paragraph"; text: string }
  | { type: "list"; ordered: boolean; items: string[] }
  | { type: "code"; text: string };

export function MarkdownPreview({ markdown, onWikilink }: MarkdownPreviewProps) {
  const blocks = useMemo(() => parseMarkdown(markdown), [markdown]);
  return (
    <div className="preview text-[15px] leading-7 text-ink">
      {blocks.map((block, index) => renderBlock(block, index, onWikilink))}
    </div>
  );
}

export function wikilinkTargets(markdown: string): string[] {
  const found: string[] = [];
  const pattern = /\[\[([^\]|]+)(?:\|[^\]]+)?\]\]/g;
  for (const match of markdown.matchAll(pattern)) {
    const target = match[1]?.trim();
    if (target && !found.includes(target)) found.push(target);
  }
  return found;
}

function renderBlock(
  block: Block,
  index: number,
  onWikilink: (target: string) => void,
): ReactNode {
  const key = `${block.type}-${index}`;
  if (block.type === "heading") {
    const content = renderInline(block.text, onWikilink, key);
    if (block.level === 1) return <h1 key={key}>{content}</h1>;
    if (block.level === 2) return <h2 key={key}>{content}</h2>;
    return <h3 key={key}>{content}</h3>;
  }
  if (block.type === "list") {
    const ListTag = block.ordered ? "ol" : "ul";
    return (
      <ListTag key={key}>
        {block.items.map((item, itemIndex) => (
          <li key={`${key}-${itemIndex}`}>{renderInline(item, onWikilink, `${key}-${itemIndex}`)}</li>
        ))}
      </ListTag>
    );
  }
  if (block.type === "code") {
    return (
      <pre key={key}>
        <code>{block.text}</code>
      </pre>
    );
  }
  return <p key={key}>{renderInline(block.text, onWikilink, key)}</p>;
}

function renderInline(text: string, onWikilink: (target: string) => void, keyPrefix: string): ReactNode[] {
  const nodes: ReactNode[] = [];
  const pattern = /\[\[([^\]|]+)(?:\|([^\]]+))?\]\]|`([^`]+)`|\*\*([^*]+)\*\*|\*([^*]+)\*/g;
  let last = 0;
  let index = 0;
  for (const match of text.matchAll(pattern)) {
    const start = match.index ?? 0;
    if (start > last) nodes.push(text.slice(last, start));
    if (match[1]) {
      const target = match[1].trim();
      const label = (match[2] ?? match[1]).trim();
      nodes.push(
        <button
          key={`${keyPrefix}-w-${index}`}
          type="button"
          className="wikilink"
          onClick={() => onWikilink(target)}
        >
          {label}
        </button>,
      );
    } else if (match[3]) {
      nodes.push(<code key={`${keyPrefix}-c-${index}`}>{match[3]}</code>);
    } else if (match[4]) {
      nodes.push(<strong key={`${keyPrefix}-b-${index}`}>{match[4]}</strong>);
    } else if (match[5]) {
      nodes.push(<em key={`${keyPrefix}-i-${index}`}>{match[5]}</em>);
    }
    last = start + match[0].length;
    index += 1;
  }
  if (last < text.length) nodes.push(text.slice(last));
  return nodes;
}

function parseMarkdown(markdown: string): Block[] {
  const lines = markdown.replace(/\r\n/g, "\n").split("\n");
  const blocks: Block[] = [];
  let paragraph: string[] = [];
  let list: { ordered: boolean; items: string[] } | null = null;
  let code: string[] | null = null;

  const flushParagraph = () => {
    if (paragraph.length === 0) return;
    blocks.push({ type: "paragraph", text: paragraph.join(" ") });
    paragraph = [];
  };
  const flushList = () => {
    if (!list) return;
    blocks.push({ type: "list", ordered: list.ordered, items: list.items });
    list = null;
  };

  for (const line of lines) {
    if (code) {
      if (line.trim().startsWith("```")) {
        blocks.push({ type: "code", text: code.join("\n") });
        code = null;
      } else {
        code.push(line);
      }
      continue;
    }
    if (line.trim().startsWith("```")) {
      flushParagraph();
      flushList();
      code = [];
      continue;
    }
    const heading = /^(#{1,3})\s+(.*)$/.exec(line);
    if (heading?.[1] && heading[2]) {
      flushParagraph();
      flushList();
      blocks.push({
        type: "heading",
        level: heading[1].length as 1 | 2 | 3,
        text: heading[2].trim(),
      });
      continue;
    }
    const bullet = /^\s*[-*]\s+(.*)$/.exec(line);
    const ordered = /^\s*\d+\.\s+(.*)$/.exec(line);
    if (bullet?.[1] || ordered?.[1]) {
      flushParagraph();
      const orderedList = Boolean(ordered);
      if (!list || list.ordered !== orderedList) {
        flushList();
        list = { ordered: orderedList, items: [] };
      }
      list.items.push((bullet?.[1] ?? ordered?.[1] ?? "").trim());
      continue;
    }
    if (!line.trim()) {
      flushParagraph();
      flushList();
      continue;
    }
    flushList();
    paragraph.push(line.trim());
  }
  if (code) blocks.push({ type: "code", text: code.join("\n") });
  flushParagraph();
  flushList();
  return blocks;
}
