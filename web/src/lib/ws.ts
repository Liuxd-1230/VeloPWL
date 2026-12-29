import type { AcResponse, CircuitIR, PopResponse } from "../types";

export interface WsSimResult {
  type: "result";
  pop: PopResponse;
  ac?: AcResponse;
  elapsedMs: number;
}

export type WsStatus = "connecting" | "open" | "closed";

export class SimWsClient {
  private ws: WebSocket | null = null;
  private statusCb: (s: WsStatus) => void;
  private resultCb: (r: WsSimResult) => void;
  private errorCb: (msg: string) => void;
  private reconnectTimer: number | null = null;
  private closedByUser = false;
  private inFlight = false;
  private queuedPayload: string | null = null;

  constructor(
    onStatus: (s: WsStatus) => void,
    onResult: (r: WsSimResult) => void,
    onError: (msg: string) => void
  ) {
    this.statusCb = onStatus;
    this.resultCb = onResult;
    this.errorCb = onError;
    this.connect();
  }

  private getUrl(): string {
    const proto = window.location.protocol === "https:" ? "wss:" : "ws:";
    return `${proto}//${window.location.host}/ws/sim`;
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
        this.inFlight = false;
        try {
          const data = JSON.parse(String(ev.data));
          if (data.type === "result") {
            this.resultCb(data as WsSimResult);
          } else if (data.type === "error") {
            this.errorCb(data.message || "WebSocket simulation error");
          }
        } catch (err) {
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
    includeOneCycle = true
  ): boolean {
    const payload = JSON.stringify({
      type: "run",
      circuit,
      overrides,
      runAc,
      includeOneCycle,
    });
    if (!this.ws || this.ws.readyState !== WebSocket.OPEN) {
      return false;
    }
    if (this.inFlight) {
      // Coalesce rapid slider drags so only the latest state runs next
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
