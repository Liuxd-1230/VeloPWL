import React from "react";
import { loadWave } from "./lib/wave";
import { createRoot } from "react-dom/client";
import "./styles.css";
import App from "./App";
import { ensureLocalSession, installLocalAuth } from "./lib/localAuth";

installLocalAuth();

void ensureLocalSession().then(() => loadWave()).catch(() => {
  const banner = document.createElement("div");
  banner.setAttribute("role", "alert");
  banner.textContent = "波形计算模块加载失败。请重新构建前端或检查 wave.wasm 后刷新。";
  document.body.prepend(banner);
}).finally(() => {
  createRoot(document.getElementById("root")!).render(
    <React.StrictMode>
      <App />
    </React.StrictMode>
  );
});
