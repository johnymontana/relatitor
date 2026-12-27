// Relate 1.6 sends eleven update counters with successful execution.
// Only the owning worker reads the envelopes. No rows or text cross here.
const effects = [
  "nodes_created","nodes_deleted","relationships_created","relationships_deleted",
  "properties_set","labels_added","labels_removed","indexes_added","indexes_removed",
  "constraints_added","constraints_removed",
];

function effect(wire) {
  // Avoid duplicating an arbitrarily large application result.
  if (wire.length > (8 << 20)) return "unknown";
  const {error,stats} = JSON.parse(wire);
  if (error) return;
  if (!effects.every(key => Number.isSafeInteger(stats?.[key]) && stats[key] >= 0)) return "unknown";
  if (effects.some(key => stats[key] > 0)) return "commit";
}

export function createChanges(send) {
  let sequence = 0, reset = false;
  function notify(kind,bookmark) {
    const event = {kind,sequence:++sequence};
    if (bookmark) event.bookmark = bookmark;
    send(event);
  }
  return {observe({origin,operation,transaction,result,error}) {
    if (reset || origin !== "app" || error) return;
    if (operation === "reset") {
      reset = true;
      return notify("reset");
    }
    if (operation === "commit") {
      // A read-only transaction has no bookmark. Multiple staged writes
      // cross one durability boundary and yield one change.
      if (typeof result === "string" && result) notify("commit",result);
      return;
    }
    if (transaction !== "none" || !["execute","executeScript"].includes(operation)) return;
    // A script outside a transaction is a sequence of autocommits. A
    // failing statement does not erase the effects before it.
    for (const wire of operation === "executeScript" ? result : [result]) {
      let kind;
      try { kind = effect(wire); } catch { kind = "unknown"; }
      if (kind) notify(kind);
    }
  }};
}
