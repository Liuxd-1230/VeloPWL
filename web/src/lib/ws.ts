import type { AcResponse, CircuitIR, PopResponse, StabilityReport, TransientResponse } from "../types";

export interface WsSimResult {
  type: "result";
  pop: PopResponse;
  ac?: AcResponse;
  elapsedMs: number;
}

export interface WsCanvasSync {
  type: "canvas_sync";
  action: string;
  circuit: CircuitIR;
  simulation?: {
    valid?: boolean;
    pop?: PopResponse;
    ac?: AcResponse;
    transient?: TransientResponse;
    stability?: StabilityReport;
  };
}

export interface WsUiGuide {
  type: "ui_guide";
  hint?: string;
  action: {
    tab?: "scope" | "bode" | "stability";
    scope_source?: "pop" | "transient";
    view_layout?: "schematic" | "split" | "scope";
    focus_element?: string;
    ac_mode?: "auto" | "gvd" | "gvr" | "loop_gain" | "gvg" | "zout";
    ac_source?: string;
    bode_probe?: string;
    run_ac?: boolean;
    open_comp_designer?: boolean;
    open_shortcuts?: boolean;
    hint?: string;
  };
}

export interface WsScopeSnapshot {
  type: "scope_snapshot";
  session?: string;
  snapshot: Record<string, unknown>;
}

export type WsStatus = "connecting" | "open" | "closed";

export class SimWsClient {
  private ws: WebSocket | null = null;
  private statusCb: (s: WsStatus) => void;
  private resultCb: (r: WsSimResult) => void;
  private errorCb: (msg: string) => void;
  private canvasSyncCb?: (ev: WsCanvasSync) => void;
  private uiGuideCb?: (ev: WsUiGuide) => void;
  private scopeSnapshotCb?: (ev: WsScopeSnapshot) => void;
  private reconnectTimer: number | null = null;
  private closedByUser = false;
  private inFlight = false;
  private discardInFlight = false;

  public invalidate() {
    this.queuedPayload = null;
    this.discardInFlight = this.inFlight;
  }
  private queuedPayload: string | null = null;

  constructor(
    onStatus: (s: WsStatus) => void,
    onResult: (r: WsSimResult) => void,
    onError: (msg: string) => void,
    onCanvasSync?: (ev: WsCanvasSync) => void,
    onUiGuide?: (ev: WsUiGuide) => void,
    onScopeSnapshot?: (ev: WsScopeSnapshot) => void
  ) {
    this.statusCb = onStatus;
    this.resultCb = onResult;
    this.errorCb = onError;
    this.canvasSyncCb = onCanvasSync;
    this.uiGuideCb = onUiGuide;
    this.scopeSnapshotCb = onScopeSnapshot;
    this.connect();
  }

  private getUrl(): string {
    const proto = window.location.protocol === "https:" ? "wss:" : "ws:";
    const meta = document.querySelector('meta[name="velopwl-token"]');
    const token = meta?.getAttribute("content")?.trim();
    const qs = token ? `?token=${encodeURIComponent(token)}` : "";
    return `${proto}//${window.location.host}/ws/sim${qs}`;
  }

  private connect() {
    if (this.closedByUser) return;
    this.statusCb("connecting");
    try {
      const ws = new WebSocket(this.getUrl());
      this.ws = ws;
      ws.onopen = () => {
        this.statusCb("open");
        this.inFlight = false;
        if (this.queuedPayload) {
          const next = this.queuedPayload;
          this.queuedPayload = null;
          this.sendRaw(next);
        }
      };
      ws.onmessage = (ev) => {
        try {
          const data = JSON.parse(String(ev.data));
          if (data.type === "canvas_sync") {
            this.canvasSyncCb?.(data as WsCanvasSync);
            return;
          }
          if (data.type === "ui_guide") {
            this.uiGuideCb?.(data as WsUiGuide);
            return;
          }
          if (data.type === "scope_snapshot") {
            this.scopeSnapshotCb?.(data as WsScopeSnapshot);
            return;
          }
          this.inFlight = false;
          if (this.discardInFlight || this.queuedPayload) {
            // Drain the old response before sending the latest queued edit.
            this.discardInFlight = false;
          } else if (data.type === "result") {
            this.resultCb(data as WsSimResult);
          } else if (data.type === "error") {
            this.errorCb(data.message || "WebSocket simulation error");
          }
        } catch (err) {
          this.inFlight = false;
          this.errorCb(String(err));
        }
        if (this.queuedPayload) {
          const next = this.queuedPayload;
          this.queuedPayload = null;
          this.sendRaw(next);
        }
      };
      ws.onerror = () => {
        // onclose handles reconnect
      };
      ws.onclose = () => {
        this.inFlight = false;
        this.ws = null;
        this.statusCb("closed");
        if (!this.closedByUser) {
          this.reconnectTimer = window.setTimeout(() => this.connect(), 2000);
        }
      };
    } catch {
      this.statusCb("closed");
    }
  }

  private sendRaw(payload: string): boolean {
    if (!this.ws || this.ws.readyState !== WebSocket.OPEN) return false;
    this.discardInFlight = false;
    this.inFlight = true;
    this.ws.send(payload);
    return true;
  }

  public isOpen(): boolean {
    return !!this.ws && this.ws.readyState === WebSocket.OPEN;
  }

  public run(
    circuit: CircuitIR,
    overrides: Record<string, number>,
    runAc: boolean,
    includeOneCycle = true,
    acMode: "auto" | "gvd" | "gvr" | "loop_gain" | "gvg" | "zout" = "auto",
    extraProbes?: string[],
    sourceId?: string,
    outputNode?: string
  ): boolean {
    const payload = JSON.stringify({
      type: "run",
      circuit,
      overrides,
      runAc,
      includeOneCycle,
      acMode,
      extraProbes,
      sourceId: sourceId || undefined,
      outputNode: outputNode || undefined,
    });
    if (!this.ws || this.ws.readyState !== WebSocket.OPEN) {
      return false;
    }
    if (this.inFlight) {
      this.queuedPayload = payload;
      return true;
    }
    return this.sendRaw(payload);
  }

  public dispose() {
    this.closedByUser = true;
    if (this.reconnectTimer !== null) {
      window.clearTimeout(this.reconnectTimer);
    }
    this.ws?.close();
    this.ws = null;
  }
}
