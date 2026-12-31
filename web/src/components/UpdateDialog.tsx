import { version as appVersion } from "../../package.json";
import { useEffect, useState } from "react";
import { CheckCircle2, CloudDownload, ExternalLink, RefreshCw, ShieldCheck } from "lucide-react";
import { apiApplyUpdate, apiCheckUpdate, type RemoteUpdateInfo } from "../api";
import { ModalDialog } from "./ModalDialog";

interface Props {
  open: boolean;
  onClose: () => void;
  initialInfo: RemoteUpdateInfo | null;
  onInfoUpdated: (info: RemoteUpdateInfo) => void;
}

function formatBytes(n: number | null | undefined): string {
  if (!n || n <= 0) return "-";
  if (n >= 1024 * 1024) return `${(n / (1024 * 1024)).toFixed(2)} MB`;
  if (n >= 1024) return `${(n / 1024).toFixed(1)} KB`;
  return `${n} B`;
}

export function UpdateDialog({ open, onClose, initialInfo, onInfoUpdated }: Props) {
  const [info, setInfo] = useState<RemoteUpdateInfo | null>(initialInfo);
  const [checking, setChecking] = useState(false);
  const [applying, setApplying] = useState(false);
  const [restarting, setRestarting] = useState(false);
  const [statusMsg, setStatusMsg] = useState<string | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  useEffect(() => {
    setInfo(initialInfo);
  }, [initialInfo]);

  const handleCheck = async () => {
    setChecking(true);
    setErrorMsg(null);
    setStatusMsg(null);
    try {
      const next = await apiCheckUpdate();
      setInfo(next);
      onInfoUpdated(next);
    } catch (e) {
      setErrorMsg(e instanceof Error ? e.message : String(e));
    } finally {
      setChecking(false);
    }
  };

  useEffect(() => {
    if (open && !info) {
      void handleCheck();
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  const handleApply = async () => {
    setApplying(true);
    setErrorMsg(null);
    setStatusMsg("正在从远端下载更新包并验证发布签名与 SHA-256 摘要…");
    try {
      const res = await apiApplyUpdate();
      setRestarting(true);
      setStatusMsg(
        `${res.message}（SHA-256 ${res.sha256Verified ? "已验证" : "已计算"}，共 ${res.extractedFiles} 个文件）`
      );
      // Poll /api/health until the upgraded server comes back online with the target version
      const started = Date.now();
      const poll = async () => {
        if (Date.now() - started > 45_000) {
          setRestarting(false);
          setStatusMsg(null);
          setErrorMsg(
            `等待新版本 (v${res.toVersion ?? "latest"}) 服务响应超时，更新状态未知。请检查安装目录是否已替换，或直接下载最新安装包覆盖安装。`
          );
          return;
        }
        try {
          const r = await fetch("/api/health", { cache: "no-store" });
          if (r.ok) {
            const h = (await r.json()) as { version?: string };
            if (res.toVersion && h.version === res.toVersion) {
              window.location.reload();
              return;
            }
          }
        } catch {
          // Server is restarting; keep polling
        }
        window.setTimeout(poll, 1200);
      };
      window.setTimeout(poll, 1800);
    } catch (e) {
      setErrorMsg(e instanceof Error ? e.message : String(e));
      setStatusMsg(null);
    } finally {
      setApplying(false);
    }
  };

  return (
    <ModalDialog open={open} onClose={onClose} title="远程更新与版本中心 (GitHub Releases)">
      <div style={{ display: "flex", flexDirection: "column", gap: 12 }}>
        <div
          style={{
            display: "grid",
            gridTemplateColumns: "1fr 1fr",
            gap: 10,
            padding: 12,
            borderRadius: 10,
            border: "1px solid var(--border)",
            background: "var(--panel-2)",
          }}
        >
          <div>
            <div className="muted" style={{ fontSize: 11 }}>当前安装版本</div>
            <div className="numeric" style={{ fontSize: 16, fontWeight: 700, marginTop: 2 }}>
              v{info?.currentVersion ?? appVersion}
            </div>
          </div>
          <div>
            <div className="muted" style={{ fontSize: 11 }}>远端最新 Release</div>
            <div className="numeric" style={{ fontSize: 16, fontWeight: 700, marginTop: 2 }}>
              {info?.latestVersion ? `v${info.latestVersion}` : checking ? "检查中…" : "未获取"}
            </div>
          </div>
        </div>

        <div style={{ fontSize: 12, display: "flex", flexDirection: "column", gap: 6 }}>
          <div className="muted">
            更新通道：<span className="numeric">github.com/{info?.repo ?? "Liuxd-1230/VeloPWL"}</span>
          </div>
          {info?.installDir && (
            <div className="muted">
              安装目录：<span className="numeric">{info.installDir}</span>
            </div>
          )}
          {info?.assetName && (
            <div className="muted">
              更新包：<span className="numeric">{info.assetName}</span>（{formatBytes(info.assetSize)}）
            </div>
          )}
          {info?.sha256 && (
            <div style={{ display: "flex", alignItems: "center", gap: 6, color: "var(--ok)" }}>
              <ShieldCheck size={14} />
              <span className="numeric" style={{ fontSize: 11 }}>
                SHA-256: {info.sha256.slice(0, 20)}…{info.sha256.slice(-12)}
              </span>
            </div>
          )}
        </div>

        {info?.message && !errorMsg && (
          <div
            style={{
              display: "flex",
              alignItems: "center",
              gap: 8,
              padding: "8px 10px",
              borderRadius: 8,
              fontSize: 12,
              background: info.updateAvailable ? "rgba(37, 99, 235, 0.1)" : "rgba(16, 185, 129, 0.1)",
              color: info.updateAvailable ? "var(--accent)" : "var(--ok)",
            }}
          >
            {info.updateAvailable ? <CloudDownload size={15} /> : <CheckCircle2 size={15} />}
            <span>{info.message}</span>
          </div>
        )}

        {statusMsg && (
          <div
            style={{
              padding: "8px 10px",
              borderRadius: 8,
              fontSize: 12,
              background: "rgba(37, 99, 235, 0.1)",
              color: "var(--accent)",
            }}
          >
            {statusMsg}
          </div>
        )}

        {errorMsg && (
          <div
            style={{
              padding: "8px 10px",
              borderRadius: 8,
              fontSize: 12,
              background: "rgba(239, 68, 68, 0.12)",
              color: "var(--err)",
            }}
          >
            {errorMsg}
          </div>
        )}

        {info?.releaseNotes && (
          <div
            style={{
              maxHeight: 170,
              overflowY: "auto",
              padding: 10,
              borderRadius: 8,
              border: "1px solid var(--border)",
              background: "var(--bg)",
              fontSize: 12,
              whiteSpace: "pre-wrap",
              lineHeight: 1.5,
            }}
          >
            {info.releaseNotes}
          </div>
        )}

        <div className="muted" style={{ fontSize: 11.5, lineHeight: 1.5 }}>
          注：从 v0.3.x 及更早版本升级到包含原生桌面端 <code>VeloPWL.exe</code> 的 v0.4+，建议直接运行新版 Windows 安装包或重新解压便携 ZIP。
        </div>

        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, marginTop: 4 }}>
          <a
            href={info?.releaseUrl ?? "https://github.com/Liuxd-1230/VeloPWL/releases"}
            target="_blank"
            rel="noreferrer"
            className="btn"
            style={{ textDecoration: "none" }}
          >
            <ExternalLink size={13} /> 打开 GitHub Releases
          </a>

          <div style={{ display: "flex", gap: 8 }}>
            <button
              type="button"
              className="btn"
              onClick={() => void handleCheck()}
              disabled={checking || applying || restarting}
            >
              <RefreshCw size={13} /> {checking ? "检查中…" : "重新检查"}
            </button>
            {info?.updateAvailable && info.canSelfUpdate && (
              <button
                type="button"
                className="btn primary"
                onClick={() => void handleApply()}
                disabled={applying || restarting}
              >
                <CloudDownload size={13} /> {restarting ? "正在重启升级…" : applying ? "下载校验中…" : "一键远程升级"}
              </button>
            )}
          </div>
        </div>
      </div>
    </ModalDialog>
  );
}
