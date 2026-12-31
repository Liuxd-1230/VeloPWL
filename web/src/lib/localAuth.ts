/** Bootstrap the local session cookie / token used by the loopback API. */

function readMetaToken(): string | null {
  const meta = document.querySelector('meta[name="velopwl-token"]');
  const value = meta?.getAttribute("content")?.trim();
  return value ? value : null;
}

export async function ensureLocalSession(): Promise<void> {
  try {
    await fetch("/api/session", { credentials: "include", cache: "no-store" });
  } catch {
    // Health checks and the UI can still surface a later API error.
  }
}

export function installLocalAuth(): void {
  const originalFetch = window.fetch.bind(window);
  window.fetch = (input: RequestInfo | URL, init?: RequestInit) => {
    const url = new URL(input instanceof Request ? input.url : input, window.location.href);
    if (url.origin !== window.location.origin || !url.pathname.startsWith("/api/")) {
      return originalFetch(input, init);
    }
    const headers = new Headers(
      init?.headers ?? (input instanceof Request ? input.headers : undefined)
    );
    const token = readMetaToken();
    if (token && !headers.has("X-VeloPWL-Token")) {
      headers.set("X-VeloPWL-Token", token);
    }
    return originalFetch(input, {
      ...init,
      headers,
      credentials: init?.credentials ?? "include",
    });
  };
}
