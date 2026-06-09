type RankProps = {
  onBack: () => void;
};

function Rank({ onBack }: RankProps) {
  const inputBoxes = Array.from({ length: 10 }, (_, index) => index + 1);
  const pickSlots = Array.from({ length: 10 }, (_, index) => index + 1);
  const heroSlots = Array.from({ length: 127 }, (_, index) => index + 1);

  return (
    <main className="container">
      <h1>This is the Rank page</h1>
      <div className="rank-top-row">
        {inputBoxes.map((inputNumber) => (
          <div key={inputNumber} className="rank-player-slot">
            <input
              className="rank-input"
              type="text"
              placeholder={`ID ${inputNumber}`}
            />
            <div className="rank-avatar-slot" aria-label={`player avatar ${inputNumber}`}>
              Avatar
            </div>
          </div>
        ))}
      </div>
      <div className="rank-pick-section">
        <p className="rank-section-title">Picked / Unpicked Slots</p>
        <div className="rank-pick-row">
          {pickSlots.map((slotNumber) => (
            <div key={slotNumber} className="rank-pick-slot">
              Slot {slotNumber}
            </div>
          ))}
        </div>
      </div>
      <div className="rank-hero-section">
        <p className="rank-section-title">Hero Matrix</p>
        <div className="rank-hero-grid">
          {heroSlots.map((heroNumber) => (
            <div key={heroNumber} className="rank-hero-slot">
              H{heroNumber}
            </div>
          ))}
        </div>
      </div>
      <p>We can build the rank-related UI here next.</p>
      <button type="button" onClick={onBack}>
        Back to App
      </button>
    </main>
  );
}

export default Rank;
