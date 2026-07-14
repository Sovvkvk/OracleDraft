import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import Counter from "./counter/counter";

const isCounterWindow = new URLSearchParams(window.location.search).get("view") === "counter";

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    {isCounterWindow ? <Counter /> : <App />}
  </React.StrictMode>,
);
