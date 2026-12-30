//! Safe recursive-descent waveform math expression evaluator (no eval/Function).

export function extractProbeRefs(expr: string): string[] {
  const re = /\b([vis])\(([A-Za-z0-9_]+)\)/gi;
  const set = new Set<string>();
  let m: RegExpExecArray | null;
  while ((m = re.exec(expr)) !== null) {
    set.add(`${m[1].toLowerCase()}(${m[2]})`);
  }
  return Array.from(set);
}

type Token =
  | { type: "num"; v: number }
  | { type: "probe"; name: string }
  | { type: "ident"; name: string }
  | { type: "op"; op: string }
  | { type: "lparen" }
  | { type: "rparen" }
  | { type: "comma" };

function tokenize(src: string): Token[] {
  const tokens: Token[] = [];
  let i = 0;
  const n = src.length;
  while (i < n) {
    const ch = src[i];
    if (/\s/.test(ch)) {
      i++;
      continue;
    }
    if (/[0-9.]/.test(ch)) {
      let j = i;
      while (j < n && /[0-9.eE+-]/.test(src[j])) {
        if ((src[j] === "+" || src[j] === "-") && j > i && src[j - 1] !== "e" && src[j - 1] !== "E") {
          break;
        }
        j++;
      }
      const num = Number(src.slice(i, j));
      if (!Number.isFinite(num)) throw new Error(`无效数字: ${src.slice(i, j)}`);
      tokens.push({ type: "num", v: num });
      i = j;
      continue;
    }
    if (/[A-Za-z_]/.test(ch)) {
      let j = i;
      while (j < n && /[A-Za-z0-9_]/.test(src[j])) j++;
      const ident = src.slice(i, j);
      const low = ident.toLowerCase();
      // Check probe pattern v(node), i(elem), s(sig)
      if ((low === "v" || low === "i" || low === "s") && src[j] === "(") {
        let k = j + 1;
        while (k < n && src[k] !== ")") k++;
        if (k >= n) throw new Error(`探针 ${ident}(...) 缺少右括号`);
        const target = src.slice(j + 1, k).trim();
        if (!target) throw new Error(`探针 ${ident}() 不能为空`);
        tokens.push({ type: "probe", name: `${low}(${target})` });
        i = k + 1;
        continue;
      }
      tokens.push({ type: "ident", name: low });
      i = j;
      continue;
    }
    if ("+-*/^".includes(ch)) {
      tokens.push({ type: "op", op: ch });
      i++;
      continue;
    }
    if (ch === "(") {
      tokens.push({ type: "lparen" });
      i++;
      continue;
    }
    if (ch === ")") {
      tokens.push({ type: "rparen" });
      i++;
      continue;
    }
    if (ch === ",") {
      tokens.push({ type: "comma" });
      i++;
      continue;
    }
    throw new Error(`不支持的字符: '${ch}'`);
  }
  return tokens;
}

type AstNode =
  | { k: "num"; v: number }
  | { k: "probe"; name: string }
  | { k: "neg"; a: AstNode }
  | { k: "bin"; op: string; l: AstNode; r: AstNode }
  | { k: "call"; fn: string; args: AstNode[] };

function parseAst(tokens: Token[]): AstNode {
  let pos = 0;
  const peek = () => tokens[pos];
  const take = () => tokens[pos++];

  function parseExpr(): AstNode {
    let left = parseTerm();
    while (peek()?.type === "op" && ((peek() as any).op === "+" || (peek() as any).op === "-")) {
      const op = (take() as any).op;
      left = { k: "bin", op, l: left, r: parseTerm() };
    }
    return left;
  }

  function parseTerm(): AstNode {
    let left = parsePower();
    while (peek()?.type === "op" && ((peek() as any).op === "*" || (peek() as any).op === "/")) {
      const op = (take() as any).op;
      left = { k: "bin", op, l: left, r: parsePower() };
    }
    return left;
  }

  function parsePower(): AstNode {
    let left = parseUnary();
    if (peek()?.type === "op" && (peek() as any).op === "^") {
      take();
      left = { k: "bin", op: "^", l: left, r: parsePower() };
    }
    return left;
  }

  function parseUnary(): AstNode {
    if (peek()?.type === "op" && (peek() as any).op === "-") {
      take();
      return { k: "neg", a: parseUnary() };
    }
    if (peek()?.type === "op" && (peek() as any).op === "+") {
      take();
      return parseUnary();
    }
    return parsePrimary();
  }

  function parsePrimary(): AstNode {
    const t = peek();
    if (!t) throw new Error("表达式意外结束");
    if (t.type === "num") {
      take();
      return { k: "num", v: t.v };
    }
    if (t.type === "probe") {
      take();
      return { k: "probe", name: t.name };
    }
    if (t.type === "ident") {
      take();
      if (peek()?.type === "lparen") {
        take();
        const args: AstNode[] = [];
        if (peek()?.type !== "rparen") {
          args.push(parseExpr());
          while (peek()?.type === "comma") {
            take();
            args.push(parseExpr());
          }
        }
        if (peek()?.type !== "rparen") throw new Error(`函数 ${t.name}(...) 缺少右括号`);
        take();
        return { k: "call", fn: t.name, args };
      }
      if (t.name === "pi") return { k: "num", v: Math.PI };
      throw new Error(`未知变量 '${t.name}'（探针请写 v(node)、i(elem) 或 s(sig)）`);
    }
    if (t.type === "lparen") {
      take();
      const e = parseExpr();
      if (peek()?.type !== "rparen") throw new Error("缺少右括号 ')'");
      take();
      return e;
    }
    throw new Error("无效表达式语法");
  }

  const root = parseExpr();
  if (pos < tokens.length) throw new Error("表达式末尾存在多余符号");
  return root;
}

function evalNode(node: AstNode, series: Record<string, number[]>, len: number): number[] {
  switch (node.k) {
    case "num":
      return new Array(len).fill(node.v);
    case "probe": {
      const arr = series[node.name];
      if (!arr || arr.length !== len) {
        throw new Error(`缺少探针数据 ${node.name}（请确认节点/器件存在并已仿真）`);
      }
      return arr;
    }
    case "neg": {
      const a = evalNode(node.a, series, len);
      return a.map((x) => -x);
    }
    case "bin": {
      const l = evalNode(node.l, series, len);
      const r = evalNode(node.r, series, len);
      const out = new Array<number>(len);
      for (let i = 0; i < len; i++) {
        const a = l[i];
        const b = r[i];
        out[i] =
          node.op === "+"
            ? a + b
            : node.op === "-"
              ? a - b
              : node.op === "*"
                ? a * b
                : node.op === "/"
                  ? Math.abs(b) > 1e-30
                    ? a / b
                    : 0
                  : Math.pow(a, b);
      }
      return out;
    }
    case "call": {
      const vals = node.args.map((a) => evalNode(a, series, len));
      if (node.fn === "abs" && vals.length === 1) return vals[0].map((x) => Math.abs(x));
      if (node.fn === "sqrt" && vals.length === 1) return vals[0].map((x) => Math.sqrt(Math.max(0, x)));
      if (node.fn === "log10" && vals.length === 1) return vals[0].map((x) => Math.log10(Math.max(1e-30, Math.abs(x))));
      if (node.fn === "min" && vals.length === 2)
        return vals[0].map((x, i) => Math.min(x, vals[1][i]));
      if (node.fn === "max" && vals.length === 2)
        return vals[0].map((x, i) => Math.max(x, vals[1][i]));
      if (node.fn === "avg" && vals.length === 1) {
        const m = vals[0].reduce((a, b) => a + b, 0) / Math.max(1, len);
        return new Array(len).fill(m);
      }
      if (node.fn === "rms" && vals.length === 1) {
        const m = Math.sqrt(vals[0].reduce((a, b) => a + b * b, 0) / Math.max(1, len));
        return new Array(len).fill(m);
      }
      throw new Error(`不支持的函数或参数数量: ${node.fn}()`);
    }
  }
}

export function evalMathExpression(
  expr: string,
  series: Record<string, number[]>,
  len: number
): { values: number[] | null; error: string | null } {
  try {
    const tokens = tokenize(expr);
    if (tokens.length === 0) return { values: null, error: "表达式为空" };
    const ast = parseAst(tokens);
    const values = evalNode(ast, series, len);
    return { values, error: null };
  } catch (e: any) {
    return { values: null, error: String(e?.message ?? e) };
  }
}

export function inferExprUnit(expr: string): string {
  const low = expr.toLowerCase();
  if (low.includes("*") && low.includes("v(") && low.includes("i(")) return "W";
  if (low.includes("i(") && !low.includes("v(")) return "A";
  if (low.includes("v(") && !low.includes("i(")) return "V";
  return "";
}
