import { useState } from "react";
import Database from "./database/database";
import Rank from "./rank/rank";
import "./App.css";

function App() {
  const [page, setPage] = useState("app");

  if (page === "database") {
    return <Database onBack={() => setPage("app")} />;
  }

  if (page === "rank") {
    return <Rank onBack={() => setPage("app")} />;
  }

  return (
    <main className="container">
      <h1>This is the App page</h1>
      <div className="row">
        <button type="button" onClick={() => setPage("database")}>
          Go to Database
        </button>
        <button type="button" onClick={() => setPage("rank")}>
          Go to Rank
        </button>
      </div>
    </main>
  );
}

export default App;
