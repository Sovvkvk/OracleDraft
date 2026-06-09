import { useState } from "react";
import Rank from "./rank/rank";
import "./App.css";

function App() {
  const [page, setPage] = useState("app");

  if (page === "rank") {
    return <Rank onBack={() => setPage("app")} />;
  }

  return (
    <main className="container">
      <h1>This is the App page</h1>
      <div className="row">
        <button type="button" onClick={() => setPage("rank")}>
          Go to Rank
        </button>
      </div>
    </main>
  );
}

export default App;
