import { useState } from "react";
import { AlertTriangle, CheckCircle2, FileUp, ShieldAlert, Upload } from "lucide-react";
import { apiImport } from "../api";
import type { CircuitElement, CircuitIR, ImportResponse } from "../types";
import { ModalDialog } from "./ModalDialog";

interface ImportDialogProps {
  open: boolean;
  onClose: () => void;
  onLoadCircuit: (circuit: CircuitIR) => boolean;
  onAppendElements: (elements: CircuitElement[]) => void;
  onImportFailed?: () => void;
}

const SAMPLE_SPICE_BUCK = `* VeloPWL Plain-Text SPICE Buck Example (12V -> 5V)
.param Vin=12 D=0.416667 fsw=200k L=47u C=220u Rload=5
.model D_IDEAL D(Ron=0.02 Roff=100meg Vfwd=0.3)
V1 vin 0 DC $Vin
S1 vin sw 0 0 SMOD FREQ=$fsw DUTY=$D
.model SMOD SW(Ron=0.05 Roff=10meg)
D1 0 sw D_IDEAL
L1 sw vout $L IC=0
C1 vout 0 $C IC=0
R1 vout 0 $Rload
.tran 15m
.end`;

const SAMPLE_ENCRYPTED = `*ENCRYPTED VENDOR MODEL
.PROT
* This file simulates a protected vendor subcircuit
V1 a 0 DC 12
.UNPROT
.end`;

export function ImportDialog({
  open,
  onClose,
  onLoadCircuit,
  onAppendElements,
  onImportFailed,
}: ImportDialogProps) {
  const [mode, setMode] = useState<"spice" | "datasheet">("spice");
  const [spiceText, setSpiceText] = useState<string>(SAMPLE_SPICE_BUCK);
  const [uploadedName, setUploadedName] = useState<string>("");

  // Datasheet form state
  const [dsKind, setDsKind] = useState<"mosfet" | "diode">("mosfet");
  const [dsId, setDsId] = useState("Q1");
  const [dsP, setDsP] = useState("vin");
  const [dsN, setDsN] = useState("sw");
  const [rdsOn, setRdsOn] = useState("0.018");
  const [rOff, setROff] = useState("10000000");
  const [vdsMax, setVdsMax] = useState("60");
  const [idMax, setIdMax] = useState("30");
  const [hasBodyDiode, setHasBodyDiode] = useState(true);
  const [bodyVf, setBodyVf] = useState("0.7");
  const [clkFreq, setClkFreq] = useState("200000");
  const [clkDuty, setClkDuty] = useState("0.42");

  // Diode datasheet fields
  const [vfV, setVfV] = useState("0.45");
  const [ifTestA, setIfTestA] = useState("5");
  const [rdOhm, setRdOhm] = useState("");
  const [irLeakUa, setIrLeakUa] = useState("50");
  const [vrTestV, setVrTestV] = useState("40");

  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [res, setRes] = useState<ImportResponse | null>(null);

  async function submitImport() {
    setBusy(true);
    setErr(null);
    setRes(null);
    try {
      if (mode === "spice") {
        const isSxsch =
          spiceText.includes("SIMetrixFile") ||
          /\.(sxsch|sxcmp|sxsmp|wxsch)$/i.test(uploadedName);
        const out = await apiImport({
          mode: isSxsch ? "sxsch" : "spice",
          name: uploadedName ? uploadedName.replace(/\.[^.]+$/, "") : undefined,
          text: spiceText,
        });
        setRes(out);
        if (!out.ok) onImportFailed?.();
      } else {
        const spec =
          dsKind === "mosfet"
            ? {
                kind: "mosfet",
                id: dsId || "Q1",
                p: dsP || "vin",
                n: dsN || "sw",
                rds_on_ohm: Number(rdsOn) || 0.02,
                r_off_ohm: Number(rOff) || 1e7,
                v_ds_max: Number(vdsMax) || 60,
                i_d_max: Number(idMax) || 20,
                body_diode_vf: hasBodyDiode ? Number(bodyVf) || 0.7 : null,
                control: {
                  type: "clock",
                  freq: Number(clkFreq) || 200000,
                  duty: Number(clkDuty) || 0.42,
                  phaseDeg: 0,
                },
              }
            : {
                kind: "diode",
                id: dsId || "D_FIT",
                anode: dsP || "gnd",
                cathode: dsN || "sw",
                vf_v: Number(vfV) || 0.45,
                if_test_a: Number(ifTestA) || 5,
                rd_ohm: rdOhm.trim() ? Number(rdOhm) : null,
                ir_leak_ua: Number(irLeakUa) || 10,
                vr_test_v: Number(vrTestV) || 40,
              };
        const out = await apiImport({ mode: "datasheet", spec });
        setRes(out);
        if (!out.ok) onImportFailed?.();
      }
    } catch (e: any) {
      setErr(String(e?.message ?? e));
      onImportFailed?.();
    } finally {
      setBusy(false);
    }
  }

  return (
    <ModalDialog
      open={open}
      onClose={onClose}
      title="开放器件与原理图导入"
      subtitle="支持 SIMetrix/SIMPLIS (.sxsch / .sxcmp / .sxsmp / .wxsch)、明文 SPICE 网表 (.cir/.sp) 与 Datasheet PWL 拟合"
      wide
    >
      <div className="row" style={{ marginBottom: 10 }}>
        <div className="seg">
          <button
            type="button"
            className={mode === "spice" ? "active" : ""}
            onClick={() => {
              setMode("spice");
              setRes(null);
              setErr(null);
            }}
          >
            SIMetrix (.sxsch/.sxcmp/.wxsch) / SPICE 网表
          </button>
          <button
            type="button"
            className={mode === "datasheet" ? "active" : ""}
            onClick={() => {
              setMode("datasheet");
              setRes(null);
              setErr(null);
            }}
          >
            Datasheet → PWL 拟合
          </button>
        </div>

        {mode === "spice" && (
          <div className="btn-group">
            <button
              type="button"
              className="btn btn-xs"
              onClick={() => setSpiceText(SAMPLE_SPICE_BUCK)}
            >
              填入 Buck 示例
            </button>
            <button
              type="button"
              className="btn btn-xs"
              onClick={() => setSpiceText(SAMPLE_ENCRYPTED)}
              title="测试加密保护模型拦截 (IMP-E001)"
            >
              <ShieldAlert size={12} /> 加密拦截示例
            </button>
            <label className="btn btn-xs file-btn">
              <FileUp size={12} /> 读取文件 (.sxsch/.sxcmp/.wxsch/.cir)
              <input
                type="file"
                accept=".sxsch,.sxcmp,.sxsmp,.wxsch,.cir,.sp,.net,.lib,.txt"
                hidden
                onChange={(e) => {
                  const f = e.target.files?.[0];
                  if (!f) return;
                  setUploadedName(f.name);
                  f.text().then((t) => setSpiceText(t));
                  e.target.value = "";
                }}
              />
            </label>
          </div>
        )}
      </div>

      {mode === "spice" ? (
        <div className="field">
          <textarea
            className="code-area numeric"
            rows={10}
            value={spiceText}
            onChange={(e) => setSpiceText(e.target.value)}
            placeholder="粘贴明文 SPICE / SIMPLIS 网表..."
          />
        </div>
      ) : (
        <div className="ds-form">
          <div className="row" style={{ marginBottom: 8 }}>
            <div className="seg seg-sm">
              <button
                type="button"
                className={dsKind === "mosfet" ? "active" : ""}
                onClick={() => {
                  setDsKind("mosfet");
                  setDsId("Q1");
                  setDsP("vin");
                  setDsN("sw");
                }}
              >
                MOSFET 开关
              </button>
              <button
                type="button"
                className={dsKind === "diode" ? "active" : ""}
                onClick={() => {
                  setDsKind("diode");
                  setDsId("D_SCHOTTKY");
                  setDsP("gnd");
                  setDsN("sw");
                }}
              >
                肖特基 / 快恢复二极管
              </button>
            </div>
          </div>

          <div className="form-grid">
            <label className="field">
              <span>器件 ID</span>
              <input className="input" value={dsId} onChange={(e) => setDsId(e.target.value)} />
            </label>
            <label className="field">
              <span>{dsKind === "mosfet" ? "漏极 / P 节点" : "阳极 (Anode)"}</span>
              <input className="input" value={dsP} onChange={(e) => setDsP(e.target.value)} />
            </label>
            <label className="field">
              <span>{dsKind === "mosfet" ? "源极 / N 节点" : "阴极 (Cathode)"}</span>
              <input className="input" value={dsN} onChange={(e) => setDsN(e.target.value)} />
            </label>

            {dsKind === "mosfet" ? (
              <>
                <label className="field">
                  <span>RDS(on) (Ω)</span>
                  <input className="input numeric" value={rdsOn} onChange={(e) => setRdsOn(e.target.value)} />
                </label>
                <label className="field">
                  <span>R_off (Ω)</span>
                  <input className="input numeric" value={rOff} onChange={(e) => setROff(e.target.value)} />
                </label>
                <label className="field">
                  <span>Vds_max (V) / Id_max (A)</span>
                  <div className="btn-group">
                    <input className="input numeric" value={vdsMax} onChange={(e) => setVdsMax(e.target.value)} />
                    <input className="input numeric" value={idMax} onChange={(e) => setIdMax(e.target.value)} />
                  </div>
                </label>
                <label className="field">
                  <span>驱动频率 (Hz)</span>
                  <input className="input numeric" value={clkFreq} onChange={(e) => setClkFreq(e.target.value)} />
                </label>
                <label className="field">
                  <span>驱动占空比 (0~1)</span>
                  <input className="input numeric" value={clkDuty} onChange={(e) => setClkDuty(e.target.value)} />
                </label>
                <label className="field">
                  <span className="check-row">
                    <input
                      type="checkbox"
                      checked={hasBodyDiode}
                      onChange={(e) => setHasBodyDiode(e.target.checked)}
                    />
                    生成反并联体二极管 (Vf, V)
                  </span>
                  <input
                    className="input numeric"
                    value={bodyVf}
                    disabled={!hasBodyDiode}
                    onChange={(e) => setBodyVf(e.target.value)}
                  />
                </label>
              </>
            ) : (
              <>
                <label className="field">
                  <span>正向压降 Vf (V)</span>
                  <input className="input numeric" value={vfV} onChange={(e) => setVfV(e.target.value)} />
                </label>
                <label className="field">
                  <span>测试电流 If (A)</span>
                  <input className="input numeric" value={ifTestA} onChange={(e) => setIfTestA(e.target.value)} />
                </label>
                <label className="field">
                  <span>动态电阻 Rd (Ω，留空自动估算)</span>
                  <input className="input numeric" value={rdOhm} placeholder="0.25*Vf/If" onChange={(e) => setRdOhm(e.target.value)} />
                </label>
                <label className="field">
                  <span>反向漏电流 Ir (µA)</span>
                  <input className="input numeric" value={irLeakUa} onChange={(e) => setIrLeakUa(e.target.value)} />
                </label>
                <label className="field">
                  <span>反向测试电压 Vr (V)</span>
                  <input className="input numeric" value={vrTestV} onChange={(e) => setVrTestV(e.target.value)} />
                </label>
              </>
            )}
          </div>
        </div>
      )}

      <div className="row" style={{ marginTop: 12 }}>
        <button
          type="button"
          className="btn primary"
          onClick={() => void submitImport()}
          disabled={busy}
        >
          <Upload size={14} /> {busy ? "解析拟合中…" : "执行解析 / 拟合"}
        </button>

        {res?.ok && (
          <div className="btn-group">
            {res.circuit && (
              <button
                type="button"
                className="btn primary"
                onClick={() => {
                  if (!onLoadCircuit(res.circuit!)) return;
                  onClose();
                }}
              >
                载入完整电路到画布
              </button>
            )}
            {res.elements.length > 0 && (
              <button
                type="button"
                className="btn"
                onClick={() => {
                  onAppendElements(res.elements);
                  onClose();
                }}
              >
                追加 {res.elements.length} 个元件到当前电路
              </button>
            )}
          </div>
        )}
      </div>

      {err && <div className="alert-err">{err}</div>}

      {res && (
        <div className="import-result">
          <div className="row">
            <span className={res.ok ? "c4" : "c3"} style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
              {res.ok ? <CheckCircle2 size={15} /> : <AlertTriangle size={15} />}
              {res.ok
                ? `解析成功：提取 ${res.elements.length} 个 PWL 元件${res.circuit ? "（含完整 CircuitIR）" : ""}`
                : "导入被阻止或失败"}
            </span>
          </div>

          {res.diagnostics?.length > 0 && (
            <div className="diag-list" style={{ marginTop: 8 }}>
              {res.diagnostics.map((d, i) => (
                <div key={i} className={`diag-item ${d.severity}`}>
                  <div className="diag-code">{d.code}</div>
                  <div className="diag-msg">{d.message}</div>
                </div>
              ))}
            </div>
          )}

          {res.ok && (
            <pre className="json-mini" style={{ maxHeight: 200, marginTop: 8 }}>
              {JSON.stringify(
                { metadata: res.metadata, elements: res.elements },
                null,
                2
              )}
            </pre>
          )}
        </div>
      )}
    </ModalDialog>
  );
}
