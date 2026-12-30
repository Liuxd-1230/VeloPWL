import React from "react";
import { createRoot } from "react-dom/client";
import "./styles.css";
import App from "./App";
import { ensureLocalSession, installLocalAuth } from "./lib/localAuth";

installLocalAuth();

void ensureLocalSession().finally(() => {
  createRoot(document.getElementById("root")!).render(
    <React.StrictMode>
      <App />
    </React.StrictMode>
  );
});
