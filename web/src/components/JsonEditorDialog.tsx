import { useEffect, useState } from "react";
import { Check, Copy, Download, FileUp } from "lucide-react";
import { apiValidate } from "../api";
import type { CircuitIR, Diagnostic } from "../types";
import { ModalDialog } from "./ModalDialog";

interface JsonEditorDialogProps {
  open: boolean;
  circuit: CircuitIR | null;
  onClose: () => void;
  onApply: (next: CircuitIR) => boolean;
}

export function JsonEditorDialog({ open, circuit, onClose, onApply }: JsonEditorDialogProps) {
  const [text, setText] = useState("");
  const [diags, setDiags] = useState<Diagnostic[]>([]);
  const [parseErr, setParseErr] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    if (open && circuit) {
      setText(JSON.stringify(circuit, null, 2));
      setParseErr(null);
      setDiags([]);
    }
  }, [open]);

  async function validateAndApply(applyAfter: boolean) {
    setParseErr(null);
    let parsed: CircuitIR;
    try {
      parsed = JSON.parse(text);
    } catch (e: any) {
      setParseErr(`JSON 语法错误：${e?.message ?? e}`);
      return;
    }
    try {
      const v = await apiValidate(parsed);
      setDiags(v.diagnostics ?? []);
      if (applyAfter && v.valid) {
        if (!onApply(parsed)) return;
        onClose();
      }
    } catch (e: any) {
      setParseErr(String(e?.message ?? e));
    }
  }

  function downloadJson() {
    const blob = new Blob([text], { type: "application/json" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = `${circuit?.meta?.name || "circuit"}.circuit.json`;
    a.click();
    URL.revokeObjectURL(url);
  }

  return (
    <ModalDialog
      open={open}
      onClose={onClose}
      title="CircuitIR 0.1.0 源码编辑器"
      subtitle="单一事实源 JSON · 支持在线编辑、拓扑校验与导入导出 *.circuit.json"
      wide
    >
      <div className="row" style={{ marginBottom: 8 }}>
        <div className="btn-group">
          <label className="btn btn-xs file-btn">
            <FileUp size={12} /> 打开 .circuit.json
            <input
              type="file"
              accept=".json"
              hidden
              onChange={(e) => {
                const f = e.target.files?.[0];
                if (!f) return;
                f.text().then((t) => setText(t));
                e.target.value = "";
              }}
            />
          </label>
          <button type="button" className="btn btn-xs" onClick={downloadJson}>
            <Download size={12} /> 导出 JSON
          </button>
          <button
            type="button"
            className="btn btn-xs"
            onClick={() => {
              navigator.clipboard?.writeText(text);
              setCopied(true);
              setTimeout(() => setCopied(false), 1500);
            }}
          >
            {copied ? <Check size={12} /> : <Copy size={12} />} {copied ? "已复制" : "复制"}
          </button>
        </div>
        <div className="btn-group">
          <button type="button" className="btn btn-xs" onClick={() => void validateAndApply(false)}>
            仅校验
          </button>
          <button
            type="button"
            className="btn btn-xs primary"
            onClick={() => void validateAndApply(true)}
          >
            校验并应用到画布
          </button>
        </div>
      </div>

      <textarea
        className="code-area numeric"
        rows={16}
        value={text}
        onChange={(e) => setText(e.target.value)}
        spellCheck={false}
      />

      {parseErr && <div className="alert-err">{parseErr}</div>}

      {diags.length > 0 && (
        <div className="diag-list" style={{ marginTop: 8 }}>
          {diags.map((d, i) => (
            <div key={i} className={`diag-item ${d.severity}`}>
              <div className="diag-code">{d.code}</div>
              <div className="diag-msg">{d.message}</div>
            </div>
          ))}
        </div>
      )}
    </ModalDialog>
  );
}
