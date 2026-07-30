import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import Counter from "./counter/counter";
import PlayerDetail from "./player_detail/player_detail";

const view = new URLSearchParams(window.location.search).get("view");

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    {view === "counter" ? (
      <Counter />
    ) : view === "player-detail" ? (
      <PlayerDetail />
    ) : (
      <App />
    )}
  </React.StrictMode>,
);
