// Asks the PC how it is while somebody looks, and passes on what is tapped.
"use strict";

const EVERY = 3000; // ms between two questions
const FEW = 8; // apps before "Show all"
const COLOURS = ["#8a4a9e", "#1f746c", "#55323f", "#3f62ad", "#bd2a1a", "#3b7a3a", "#b04f16", "#2a7391"];
const $ = (id) => document.getElementById(id);

let state = null;
let timer = 0;
let asking = false;
let order = []; // ids in the order they are shown, so that nothing moves under a finger
let showAll = false;
let sliding = 0; // until when the slider belongs to the finger
const rows = new Map(); // id -> row
const waiting = new Map(); // id -> when it was asked to close

const gb = (bytes) => (bytes / 2 ** 30).toFixed(1);
const size = (bytes) => (bytes >= 2 ** 30 ? `${gb(bytes)} GB` : `${Math.max(1, Math.round(bytes / 2 ** 20))} MB`);
const put = (node, text) => { if (node.textContent !== text) node.textContent = text; };

function make(tag, text, className) {
  const node = document.createElement(tag);
  if (text) node.textContent = text;
  if (className) node.className = className;
  return node;
}

function icon(button, name) {
  const use = button.querySelector("use");
  if (use.getAttribute("href") !== `#i-${name}`) use.setAttribute("href", `#i-${name}`);
}

let toastTimer = 0;
function toast(text) {
  put($("toast"), text);
  $("toast").hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { $("toast").hidden = true; }, 4000);
}

function unreachable(title, about) {
  put($("title"), title);
  put($("about"), about);
  $("rest").inert = true;
}

async function ask() {
  clearTimeout(timer);
  if (asking || document.hidden) return;
  asking = true;
  try {
    const answer = await fetch("/state", { signal: AbortSignal.timeout(6000) });
    // Tailscale answers with 502 while command-center is not running.
    if (answer.status === 502) unreachable("command-center is not running", "The PC is on, but nothing answers there.");
    else if (!answer.ok) unreachable("Your PC said no", await answer.text());
    else {
      state = await answer.json();
      show();
    }
  } catch {
    unreachable("Can't reach your PC", "It may be asleep or off, or Tailscale is off on this phone.");
  }
  asking = false;
  clearTimeout(timer);
  if (!document.hidden) timer = setTimeout(ask, EVERY);
}

/// Whether the PC did it.
async function tell(what, done) {
  try {
    const answer = await fetch("/do", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(what),
      signal: AbortSignal.timeout(8000),
    });
    if (!answer.ok) toast(answer.status === 502 ? "command-center is not running." : await answer.text());
    else if (done) toast(done);
    clearTimeout(timer);
    timer = setTimeout(ask, 400);
    return answer.ok;
  } catch {
    toast("That did not reach your PC.");
    return false;
  }
}

function show() {
  const { locked, memory, sound, song } = state;
  $("rest").inert = false;
  put($("title"), "Your PC is on");
  const facts = [];
  if (locked !== null) facts.push(locked ? "Locked" : "Unlocked");
  if (memory) facts.push(`${gb(memory.used)} of ${Math.round(memory.total / 2 ** 30)} GB in use`);
  put($("about"), facts.join(", "));

  $("lock").setAttribute("aria-pressed", locked === true);
  $("lock").disabled = locked === true;
  put($("lock").querySelector("span"), locked ? "Locked" : "Lock");

  $("mute").disabled = !sound;
  $("mute").setAttribute("aria-pressed", !!sound?.muted);
  $("sound").hidden = !sound;
  if (sound && Date.now() > sliding) {
    $("volume").value = sound.volume;
    put($("sound").querySelector("output"), `${sound.volume}%`);
  }

  $("song").hidden = !song;
  if (song) {
    put($("song").querySelector("b"), song.title);
    put($("song").querySelector("small"), song.artist);
    icon($("play"), song.playing ? "pause" : "play");
    $("play").setAttribute("aria-label", song.playing ? "Pause" : "Play");
  }
  showApps();
}

function showApps() {
  const apps = new Map(state.apps.map((app) => [app.id, app]));
  order = order.filter((id) => apps.has(id));
  for (const id of apps.keys()) if (!order.includes(id)) order.push(id);
  for (const [id, row] of rows) {
    if (apps.has(id)) continue;
    if (waiting.has(id)) toast(`${row.name} is closed.`);
    waiting.delete(id);
    row.node.remove();
    rows.delete(id);
  }
  const names = state.apps.map((app) => app.name);
  order.forEach((id, place) => {
    const app = apps.get(id);
    let row = rows.get(id);
    if (!row) {
      row = makeRow(app);
      rows.set(id, row);
    }
    if ($("apps").children[place] !== row.node) $("apps").insertBefore(row.node, $("apps").children[place] ?? null);
    row.update(app, names.indexOf(app.name) !== names.lastIndexOf(app.name));
    row.node.hidden = !showAll && place >= FEW && !row.open;
  });
  $("all").hidden = order.length <= FEW;
  put($("all"), showAll ? "Show fewer" : `Show all ${order.length}`);
}

function makeRow(app) {
  const node = make("li");
  const line = make("div", "", "row");
  const badge = make("span", [...app.name][0]?.toUpperCase() ?? "?", "badge");
  const sum = [...app.name].reduce((n, c) => n + c.codePointAt(0), 0);
  badge.style.background = COLOURS[sum % COLOURS.length];
  const name = make("span", "", "name");
  const facts = make("small");
  name.append(make("b", app.name), facts);
  const close = make("button", "Close");
  close.setAttribute("aria-label", `Close ${app.name}`);
  line.append(badge, name, close);

  const sure = make("div", "", "sure");
  const text = make("p");
  const buttons = make("div");
  const keep = make("button", "Keep");
  const force = make("button", "Force", "force");
  const nicely = make("button", "Close", "go");
  buttons.append(keep, force, nicely);
  sure.append(text, buttons);
  sure.hidden = true;
  node.append(line, sure);

  const row = { node, name: app.name, open: false };
  const turn = (open) => {
    row.open = open;
    sure.hidden = !open;
    close.hidden = open;
  };
  // Several programs of one maker may call themselves the same. Their files do not.
  const file = app.id.split("\\").pop().replace(/\.exe$/i, "");
  row.update = (now, twin) => {
    const asked = waiting.get(now.id);
    const stuck = asked && Date.now() - asked > 5000;
    const count = `${now.processes} process${now.processes === 1 ? "" : "es"}`;
    put(facts, asked && !stuck ? "Closing…" : `${twin ? `${file}, ` : ""}${size(now.memory)}, ${count}`);
    // It asks about unsaved work, went to the tray, or hangs.
    if (stuck) {
      waiting.delete(now.id);
      row.stuck = true;
      turn(true);
    }
    nicely.hidden = !now.window;
    force.className = now.window ? "force" : "go";
    put(force, now.window ? "Force" : "End");
    put(text, row.stuck ? `${row.name} is still running. It may be asking something on the PC, or have gone to the tray.`
      : now.window ? `Close ${row.name}? Force ends it at once, and unsaved work is lost.`
      : `${row.name} has no open window, so it can only be ended. Unsaved work in it is lost.`);
  };
  close.onclick = () => { row.stuck = false; turn(true); showApps(); };
  keep.onclick = () => { row.stuck = false; turn(false); };
  nicely.onclick = async () => {
    row.stuck = false;
    turn(false);
    waiting.set(app.id, Date.now());
    put(facts, "Closing…");
    if (!(await tell({ do: "close", app: app.id }))) waiting.delete(app.id);
  };
  force.onclick = async () => {
    row.stuck = false;
    turn(false);
    waiting.set(app.id, Date.now());
    if (!(await tell({ do: "end", app: app.id }))) waiting.delete(app.id);
  };
  return row;
}

$("goodnight").onclick = () => tell({ do: "goodnight" }, "Goodnight. The screens go off in a moment.");
$("screens").onclick = () => tell({ do: "screens-off" }, "Screens off. Moving the mouse turns them on.");
$("lock").onclick = () => tell({ do: "lock" }, "Locked.");
$("mute").onclick = () => tell({ do: "mute", on: !state.sound.muted });
$("play").onclick = () => tell({ do: "play-pause" });
$("next").onclick = () => tell({ do: "next-track" });
$("sleep").onclick = () => { $("sleep-sure").hidden = !$("sleep-sure").hidden; };
$("sleep-sure").querySelector("[data-no]").onclick = () => { $("sleep-sure").hidden = true; };
$("sleep-yes").onclick = () => { $("sleep-sure").hidden = true; tell({ do: "sleep" }, "Going to sleep."); };
$("all").onclick = () => { showAll = !showAll; showApps(); };

// At most one volume on its way, and always the newest one last.
let volumeBusy = false;
let volumeWanted = null;
$("volume").oninput = async () => {
  sliding = Date.now() + 2000;
  volumeWanted = Number($("volume").value);
  put($("sound").querySelector("output"), `${volumeWanted}%`);
  if (volumeBusy) return;
  volumeBusy = true;
  while (volumeWanted !== null) {
    const to = volumeWanted;
    volumeWanted = null;
    sliding = Date.now() + 2000;
    if (!(await tell({ do: "volume", to }))) break;
  }
  volumeBusy = false;
};

document.addEventListener("visibilitychange", () => {
  clearTimeout(timer);
  if (document.hidden) return;
  // Somebody looks again: the biggest first, as of now.
  if (![...rows.values()].some((row) => row.open)) order = [];
  ask();
});
ask();
