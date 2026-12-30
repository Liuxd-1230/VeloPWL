import React, { useMemo } from "react";
import katex from "katex";
import "katex/dist/katex.min.css";

interface Props {
  content: string;
}

function renderKatex(tex: string, displayMode: boolean): string {
  try {
    return katex.renderToString(tex.trim(), {
      displayMode,
      throwOnError: false,
      strict: "ignore",
      trust: false,
    });
  } catch {
    return tex;
  }
}

/** Render inline Markdown (`code`, `**bold**`, `*italic*`, `$math$`, `\(math\)`, `[text](url)`). */
function renderInline(text: string, keyPrefix: string): React.ReactNode[] {
  const nodes: React.ReactNode[] = [];
  // Order matters: inline code first so `$` inside backticks is literal!
  const tokenRe =
    /(`[^`\n]+`)|(\\\((.+?)\\\))|(\$(?!\s)([^$\n]+?)(?<!\s)\$)|(\*\*([^*\n]+?)\*\*)|(\*([^*\n]+?)\*)|(\[([^\]]+)\]\((https?:\/\/[^\s)]+)\))/g;

  let last = 0;
  let match: RegExpExecArray | null;
  let idx = 0;

  while ((match = tokenRe.exec(text)) !== null) {
    if (match.index > last) {
      nodes.push(text.slice(last, match.index));
    }
    const k = `${keyPrefix}-${idx++}`;
    if (match[1]) {
      nodes.push(
        <code key={k} className="md-code-inline">
          {match[1].slice(1, -1)}
        </code>
      );
    } else if (match[3] !== undefined) {
      nodes.push(
        <span
          key={k}
          className="md-math-inline"
          dangerouslySetInnerHTML={{ __html: renderKatex(match[3], false) }}
        />
      );
    } else if (match[5] !== undefined) {
      nodes.push(
        <span
          key={k}
          className="md-math-inline"
          dangerouslySetInnerHTML={{ __html: renderKatex(match[5], false) }}
        />
      );
    } else if (match[7] !== undefined) {
      nodes.push(<strong key={k}>{renderInline(match[7], `${k}-b`)}</strong>);
    } else if (match[9] !== undefined) {
      nodes.push(<em key={k}>{renderInline(match[9], `${k}-i`)}</em>);
    } else if (match[11] !== undefined && match[12] !== undefined) {
      nodes.push(
        <a key={k} href={match[12]} target="_blank" rel="noreferrer" className="md-link">
          {match[11]}
        </a>
      );
    }
    last = tokenRe.lastIndex;
  }

  if (last < text.length) {
    nodes.push(text.slice(last));
  }
  return nodes;
}

type Block =
  | { kind: "code"; lang: string; body: string }
  | { kind: "math"; body: string }
  | { kind: "heading"; level: number; text: string }
  | { kind: "quote"; lines: string[] }
  | { kind: "ul"; items: string[] }
  | { kind: "ol"; items: string[] }
  | { kind: "table"; headers: string[]; rows: string[][] }
  | { kind: "hr" }
  | { kind: "para"; text: string };

function parseBlocks(src: string): Block[] {
  const lines = src.replace(/\r\n/g, "\n").split("\n");
  const blocks: Block[] = [];
  let i = 0;

  while (i < lines.length) {
    const line = lines[i];
    const trimmed = line.trim();

    if (!trimmed) {
      i++;
      continue;
    }

    // Fenced code block ```lang ... ```
    const fence = trimmed.match(/^```([A-Za-z0-9_-]*)/);
    if (fence) {
      const lang = fence[1] || "";
      const bodyLines: string[] = [];
      i++;
      while (i < lines.length && !lines[i].trim().startsWith("```")) {
        bodyLines.push(lines[i]);
        i++;
      }
      if (i < lines.length) i++; // consume closing ```
      blocks.push({ kind: "code", lang, body: bodyLines.join("\n") });
      continue;
    }

    // Display math block $$ ... $$ or \[ ... \]
    if (trimmed.startsWith("$$") || trimmed.startsWith("\\[")) {
      const isBracket = trimmed.startsWith("\\[");
      const openTok = isBracket ? "\\[" : "$$";
      const closeTok = isBracket ? "\\]" : "$$";
      const afterOpen = trimmed.slice(openTok.length);
      if (afterOpen.includes(closeTok)) {
        const inner = afterOpen.slice(0, afterOpen.indexOf(closeTok));
        blocks.push({ kind: "math", body: inner });
        i++;
        continue;
      }
      const mathLines: string[] = [];
      if (afterOpen.trim()) mathLines.push(afterOpen);
      i++;
      while (i < lines.length && !lines[i].trim().endsWith(closeTok)) {
        mathLines.push(lines[i]);
        i++;
      }
      if (i < lines.length) {
        const lastLine = lines[i].trim();
        const beforeClose = lastLine.slice(0, lastLine.length - closeTok.length);
        if (beforeClose.trim()) mathLines.push(beforeClose);
        i++;
      }
      blocks.push({ kind: "math", body: mathLines.join("\n") });
      continue;
    }

    // Horizontal rule
    if (/^(-{3,}|\*{3,}|_{3,})$/.test(trimmed)) {
      blocks.push({ kind: "hr" });
      i++;
      continue;
    }

    // Heading # .. ####
    const hMatch = trimmed.match(/^(#{1,4})\s+(.+)$/);
    if (hMatch) {
      blocks.push({ kind: "heading", level: hMatch[1].length, text: hMatch[2] });
      i++;
      continue;
    }

    // Blockquote
    if (trimmed.startsWith(">")) {
      const qLines: string[] = [];
      while (i < lines.length && lines[i].trim().startsWith(">")) {
        qLines.push(lines[i].trim().replace(/^>\s?/, ""));
        i++;
      }
      blocks.push({ kind: "quote", lines: qLines });
      continue;
    }

    // Markdown table
    if (
      trimmed.includes("|") &&
      i + 1 < lines.length &&
      /^\s*\|?(\s*:?-+:?\s*\|)+\s*:?-+:?\s*\|?\s*$/.test(lines[i + 1])
    ) {
      const splitRow = (r: string) =>
        r
          .trim()
          .replace(/^\|/, "")
          .replace(/\|$/, "")
          .split("|")
          .map((c) => c.trim());
      const headers = splitRow(line);
      i += 2;
      const rows: string[][] = [];
      while (i < lines.length && lines[i].trim().includes("|") && lines[i].trim() !== "") {
        rows.push(splitRow(lines[i]));
        i++;
      }
      blocks.push({ kind: "table", headers, rows });
      continue;
    }

    // Unordered list
    if (/^[-*+]\s+/.test(trimmed)) {
      const items: string[] = [];
      while (i < lines.length && /^[-*+]\s+/.test(lines[i].trim())) {
        items.push(lines[i].trim().replace(/^[-*+]\s+/, ""));
        i++;
      }
      blocks.push({ kind: "ul", items });
      continue;
    }

    // Ordered list
    if (/^\d+\.\s+/.test(trimmed)) {
      const items: string[] = [];
      while (i < lines.length && /^\d+\.\s+/.test(lines[i].trim())) {
        items.push(lines[i].trim().replace(/^\d+\.\s+/, ""));
        i++;
      }
      blocks.push({ kind: "ol", items });
      continue;
    }

    // Paragraph (coalesce contiguous plain lines)
    const pLines: string[] = [];
    while (i < lines.length) {
      const t = lines[i].trim();
      if (
        !t ||
        t.startsWith("```") ||
        t.startsWith("$$") ||
        t.startsWith("\\[") ||
        /^#{1,4}\s+/.test(t) ||
        t.startsWith(">") ||
        /^[-*+]\s+/.test(t) ||
        /^\d+\.\s+/.test(t) ||
        /^(-{3,}|\*{3,}|_{3,})$/.test(t)
      ) {
        break;
      }
      pLines.push(lines[i]);
      i++;
    }
    blocks.push({ kind: "para", text: pLines.join("\n") });
  }

  return blocks;
}

export function RichMarkdown({ content }: Props) {
  const blocks = useMemo(() => parseBlocks(content), [content]);

  return (
    <div className="md-root">
      {blocks.map((b, idx) => {
        const k = `b-${idx}`;
        switch (b.kind) {
          case "heading": {
            const Tag = (`h${Math.min(b.level + 2, 6)}` as unknown) as "h3" | "h4" | "h5" | "h6";
            return (
              <Tag key={k} className={`md-h md-h${b.level}`}>
                {renderInline(b.text, k)}
              </Tag>
            );
          }
          case "para":
            return (
              <p key={k} className="md-p">
                {renderInline(b.text, k)}
              </p>
            );
          case "code":
            return (
              <pre key={k} className="md-pre">
                <code>{b.body}</code>
              </pre>
            );
          case "math":
            return (
              <div
                key={k}
                className="md-math-block"
                dangerouslySetInnerHTML={{ __html: renderKatex(b.body, true) }}
              />
            );
          case "quote":
            return (
              <blockquote key={k} className="md-quote">
                {b.lines.map((l, qi) => (
                  <div key={`${k}-q-${qi}`}>{renderInline(l, `${k}-q-${qi}`)}</div>
                ))}
              </blockquote>
            );
          case "ul":
            return (
              <ul key={k} className="md-list">
                {b.items.map((it, li) => (
                  <li key={`${k}-li-${li}`}>{renderInline(it, `${k}-li-${li}`)}</li>
                ))}
              </ul>
            );
          case "ol":
            return (
              <ol key={k} className="md-list">
                {b.items.map((it, li) => (
                  <li key={`${k}-li-${li}`}>{renderInline(it, `${k}-li-${li}`)}</li>
                ))}
              </ol>
            );
          case "table":
            return (
              <div key={k} className="md-table-wrap">
                <table className="md-table">
                  <thead>
                    <tr>
                      {b.headers.map((h, hi) => (
                        <th key={`${k}-th-${hi}`}>{renderInline(h, `${k}-th-${hi}`)}</th>
                      ))}
                    </tr>
                  </thead>
                  <tbody>
                    {b.rows.map((r, ri) => (
                      <tr key={`${k}-tr-${ri}`}>
                        {r.map((c, ci) => (
                          <td key={`${k}-td-${ri}-${ci}`}>
                            {renderInline(c, `${k}-td-${ri}-${ci}`)}
                          </td>
                        ))}
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            );
          case "hr":
            return <hr key={k} className="md-hr" />;
        }
      })}
    </div>
  );
}
