import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { MemoryRouter } from "react-router-dom";

import { App } from "./app/App";
import "./styles/tokens.css";
import "./styles/app.css";

const rootElement = document.getElementById("root");

if (!rootElement) {
  throw new Error("应用根节点不存在");
}

createRoot(rootElement).render(
  <StrictMode>
    <MemoryRouter initialEntries={["/workbench"]}>
      <App />
    </MemoryRouter>
  </StrictMode>,
);
