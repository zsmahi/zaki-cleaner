"use strict";

// Tout texte venu de Rust passe par `textContent` : jamais lu comme du HTML.
const { invoke } = window.__TAURI__.core;
const $ = (id) => document.getElementById(id);

/** Les règles décochées le restent d'une analyse à l'autre. */
const unchecked = new Set();
/** Seule la dernière demande change l'écran ; « Arrêter » en est une. */
let latest = 0;
/** Examens affichés : plus récents que la réponse de l'accueil, ils la remplacent. */
let exams = 0;
/** Où en est chaque entrée de la navigation, gardé pendant que l'autre est affichée. */
const place = { cleaning: "home", aside: "aside" };
let here = "cleaning";
/** Le plan montré par l'écran de confirmation. Quitter l'écran l'abandonne. */
let frozen = null;

const SCREENS = [
  "home", "working", "refused", "exam", "confirm", "moving", "report", "aside", "files",
];

/** Icônes de Windows (Segoe Fluent Icons), par catégorie. */
const ICONS = {
  "temp.user": "\u{e81c}",
  "npm.cache": "\u{e7b8}",
  "nuget.http": "\u{e753}",
  "pip.http": "\u{e896}",
  "vscode.vsix": "\u{ea86}",
};
// Cette police n'existe que sous Windows : ailleurs, le nom suffit.
document.documentElement.classList.toggle("no-icons", !navigator.userAgent.includes("Windows"));

function text(element, value) {
  element.textContent = value ?? "";
  element.hidden = !value;
}

function show(screen) {
  for (const id of SCREENS) $(id).hidden = id !== screen;
  for (const [id, track] of [["to-cleaning", "cleaning"], ["to-aside", "aside"]]) {
    $(id).disabled = screen === "moving";
    if (track === here) $(id).setAttribute("aria-current", "page");
    else $(id).removeAttribute("aria-current");
  }
  $(screen).querySelector(screen === "home" ? "#analyse" : "h1").focus();
}

/** L'utilisateur change d'entrée. */
function go(track) {
  abandon();
  here = track;
  show(place[track]);
  // Rien d'affiché : peut-être une lecture refusée, que l'on retente.
  if (track === "aside" && $("kept").hidden) refresh();
}

/** Une entrée avance. Elle ne prend pas la place de l'autre. */
function reach(screen, track = "cleaning") {
  place[track] = screen;
  if (here === track) show(screen);
}

function list(element, lines) {
  element.replaceChildren(
    ...lines.map((line) => {
      const item = document.createElement("li");
      item.textContent = line;
      return item;
    }),
  );
}

/** L'accueil : rien n'est analysé avant « Analyser ». */
async function home() {
  latest++;
  reach("home");
  await refresh();
}

/** Le disque et ce qui est de côté. */
async function refresh() {
  const before = exams;
  const found = await invoke("home").catch(() => ({
    message: "Les fichiers déjà mis de côté n’ont pas pu être lus.",
  }));
  ring(found.disk);
  // Même si une analyse a commencé entre-temps : sinon rien ne dirait ce qui est de côté.
  if (exams === before) held(found);
}

/** L'anneau : la part occupée du disque. Illisible, il reste vide et le dit. */
function ring(disk) {
  $("used").toggleAttribute("hidden", !disk);
  if (disk) $("used").setAttribute("stroke-dasharray", `${disk.used * 100} 100`);
  text($("free"), disk?.free);
  text($("capacity"), disk ? `libres sur ${disk.total}` : "Espace libre inconnu");
  text($("disk"), disk?.name);
}

/** « Mis de côté » : dans la navigation, dans sa page, et l'alerte sur chaque écran. */
function held({ aside, attention, alerts, message }) {
  for (const alert of document.querySelectorAll(".attention")) alert.hidden = !attention;
  for (const element of document.querySelectorAll(".message")) text(element, message);
  text($("held"), aside?.size);
  text($("kept-size"), aside?.size);
  $("kept").hidden = !aside;
  $("empty").hidden = Boolean(aside || attention || message);
  list($("alerts"), alerts ?? []);
  $("held-rows").replaceChildren(...(aside?.rows ?? []).map(heldRow));
}

/** Une mise de côté : sa date, ses fichiers, et de quoi les remettre en place. */
function heldRow(data) {
  const element = $("held-row").content.cloneNode(true);
  const find = (selector) => element.querySelector(selector);
  const title = data.date ? `Mis de côté le ${day(data.date)}` : "Date inconnue";
  find("h2").textContent = title;
  find("h2").id = `held-${data.id}`;
  find(".size").textContent = data.size;
  text(find(".count"), data.restorable && data.files);
  find(".alert").hidden = !data.problem;
  find(".alert :last-child").textContent = data.problem ?? "";
  for (const button of element.querySelectorAll("button")) {
    button.setAttribute("aria-describedby", `held-${data.id}`);
  }
  find(".back").hidden = !data.restorable;
  find(".back").addEventListener("click", () => putBack(data.id));
  find(".see").hidden = !data.listed;
  find(".see").addEventListener("click", () => openList(title, { kept: data.id }));
  return element;
}

function day(milliseconds) {
  const date = new Date(milliseconds);
  const format = { day: "numeric", month: "long" };
  if (date.getFullYear() !== new Date().getFullYear()) format.year = "numeric";
  // Deux mises de côté du même jour se distinguent par l'heure.
  const written = date.toLocaleDateString("fr-FR", format).replace(/^1 /, "1er ");
  return `${written} à ${date.toLocaleTimeString("fr-FR", { hour: "2-digit", minute: "2-digit" })}`;
}

/** Sans confirmation : rien ne peut être écrasé. L'examen, lui, ne vaut plus. */
async function putBack(id) {
  place.cleaning = "home";
  const report = await operate("Remise en place en cours…", "restore", { id });
  if (report.state !== "refused") return tell(report, "aside");
  reach("aside", "aside");
  text($("aside").querySelector(".message"), [report.message, ...report.details].join(" "));
}

async function analyse() {
  const mine = ++latest;
  $("rule").textContent = $("seen").textContent = "";
  $("stop").disabled = false;
  reach("working");
  const timer = setInterval(async () => {
    const { rule, seen } = await invoke("progress");
    if (mine !== latest) return;
    $("rule").textContent = rule;
    $("seen").textContent = seen;
  }, 150);
  let result;
  try {
    result = await invoke("analyse");
  } catch {
    result = { state: "refused", message: "L’analyse s’est interrompue.", details: [] };
  } finally {
    clearInterval(timer);
  }
  if (mine !== latest) return;
  if (result.state === "exam") await fill(result);
  if (mine !== latest) return;
  if (result.state === "refused") refuse("L’analyse n’a pas abouti", result);
  else reach(result.state);
}

function refuse(title, { message, details }) {
  $("refused-title").textContent = title;
  $("message").textContent = message;
  list($("reasons"), details);
  reach("refused");
}

/** Fige les cartes cochées et montre ce qui sera déplacé. Rien ne bouge encore. */
async function confirm() {
  $("go").disabled = true;
  const plan = await invoke("freeze", { rules: checked() });
  $("go").disabled = false;
  // Une autre entrée a été choisie entre-temps : rien n'est confirmé.
  if (here !== "cleaning" || $("exam").hidden) {
    if (plan.id) invoke("abandon", { id: plan.id });
    return;
  }
  if (plan.state === "refused") return refuse("Rien n’a été mis de côté", plan);
  frozen = plan.id;
  $("confirm-title").textContent = `Mettre de côté ${plan.files}\u{a0}?`;
  $("confirm-size").textContent = plan.atLeast ? `${plan.size} au moins` : plan.size;
  $("confirm-rows").replaceChildren(
    ...plan.rows.map((data) => {
      const element = card(data);
      element.querySelector("input").remove();
      return element;
    }),
  );
  $("confirm-see").textContent = plan.count > 1 ? `Voir les ${plan.files}` : "Voir le fichier";
  reach("confirm");
}

function abandon() {
  if (frozen === null) return;
  invoke("abandon", { id: frozen });
  frozen = null;
  place.cleaning = "exam";
}

const LEFT = "La place n’est pas encore libérée : elle le sera à la suppression.";

async function setAside() {
  const id = frozen;
  if (id === null) return;
  frozen = null;
  place.aside = "aside"; // un ancien rapport y serait remplacé par celui-ci
  const report = await operate("Mise de côté en cours…", "set_aside", { id });
  if (report.state === "refused") refuse("Rien n’a été mis de côté", report);
  else tell(report, "cleaning", LEFT);
}

/** Un déplacement, de son écran d'avancement à son compte rendu. */
async function operate(title, command, args) {
  latest++; // une analyse en cours est arrêtée par Rust
  $("moving-title").textContent = title;
  $("moving-count").textContent = $("closing").textContent = "";
  $("moving-bar").removeAttribute("value");
  show("moving");
  const timer = setInterval(async () => {
    const { done, total, closing } = await invoke("moved");
    if (total) {
      $("moving-bar").max = total;
      $("moving-bar").value = done;
      $("moving-count").textContent = `${number(done)} sur ${number(total)}`;
    }
    const wait = "La fenêtre pourra être fermée à la fin.";
    if (closing && !$("closing").textContent) $("closing").textContent = wait;
  }, 100);
  try {
    return await invoke(command, args);
  } catch {
    // Jamais « rien n'a bougé » sans le savoir.
    return {
      state: "report",
      title: "Le déplacement s’est interrompu",
      stopped: "Regardez dans « Mis de côté » ce qui a été déplacé.",
      reasons: [],
    };
  } finally {
    clearInterval(timer);
    await refresh();
  }
}

/** Le compte rendu, sous l'entrée `track`. */
function tell(report, track, space) {
  $("report-title").textContent = report.title;
  text($("report-size"), report.size);
  text($("report-done"), report.done && `${report.done}.`);
  text($("report-space"), report.size && space);
  $("report-stopped").hidden = !report.stopped;
  $("report-stopped").lastElementChild.textContent = report.stopped ?? "";
  $("report-reasons").replaceChildren(
    ...report.reasons.map((reason) => {
      const element = $("reason").content.cloneNode(true);
      element.querySelector(".icon").hidden = !reason.problem;
      element.querySelector("li").lastElementChild.textContent = reason.text;
      return element;
    }),
  );
  const { others } = report;
  text($("report-see"), others && (others > 1 ? `Voir ces ${number(others)} fichiers` : "Voir ce fichier"));
  reach("report", track);
}

/** Une carte, avec une case que l'appelant règle ou retire. */
function card(data) {
  const element = $("row").content.cloneNode(true);
  const find = (selector) => element.querySelector(selector);
  find(".row").dataset.rule = data.available ? data.rule : "";
  find(".icon").textContent = ICONS[data.rule] ?? "";
  find("label").textContent = data.name;
  text(find(".phrase"), data.phrase);
  find(".alert").hidden = !data.alert;
  find(".alert :last-child").textContent = data.alert ?? "";
  find(".size").textContent = data.size ? (data.atLeast ? `${data.size} au moins` : data.size) : "";
  return element;
}

function row(data) {
  const element = card(data);
  const find = (selector) => element.querySelector(selector);
  const box = find("input");
  box.id = `rule-${data.rule}`;
  box.value = data.rule;
  box.disabled = !data.available;
  box.checked = data.available && !unchecked.has(data.rule);
  box.addEventListener("change", () => {
    if (box.checked) unchecked.delete(data.rule);
    else unchecked.add(data.rule);
    total();
  });
  find(".about").id = `about-${data.rule}`;
  box.setAttribute("aria-describedby", `about-${data.rule}`);
  find("label").htmlFor = box.id;
  return element;
}

async function fill(exam) {
  $("rows").replaceChildren(...exam.rows.map(row));
  const some = exam.rows.some((data) => data.available);
  $("title").textContent = some ? "Vous pouvez mettre de côté" : "Rien à nettoyer pour l’instant.";
  for (const id of ["sum", "go", "bar"]) $(id).hidden = !some;
  text($("other-disk"), exam.otherDisk);

  const { issues } = exam;
  $("issues").hidden = !issues;
  $("issues").open = false;
  if (issues) {
    $("issues").querySelector("summary").textContent = issues.summary;
    list($("issues").querySelector("ul"), issues.details);
    text($("issues").querySelector("p"), issues.more ? `Et ${issues.more} de plus.` : "");
  }

  exams++;
  held(exam);
  await total();
}

const checked = () =>
  [...document.querySelectorAll("#rows input:checked")].map((box) => box.value);

let asked = 0;

async function total() {
  const mine = ++asked;
  const sum = await invoke("total", { rules: checked() });
  // Deux clics rapides : la dernière réponse demandée gagne.
  if (mine !== asked) return;
  $("total").textContent = sum.size;
  $("least").hidden = !sum.atLeast;
  bar(sum.parts);
  $("see").textContent = sum.count > 1 ? `Voir les ${sum.files}` : `Voir le fichier`;
  $("see").hidden = sum.count === 0;
  $("go").disabled = sum.count === 0;
}

/** La liste affichée : ce qui la désigne, et le bouton qui l'a ouverte. */
let listed;

async function openList(title, what) {
  listed = { what, opener: document.activeElement };
  $("list-title").textContent = title;
  $("list").replaceChildren();
  $("shown").textContent = "";
  $("next").hidden = true;
  show("files");
  await more();
}

/** La page suivante, à la suite des autres. */
async function more() {
  const mine = listed;
  const already = $("list").children.length;
  $("next").disabled = true;
  const { files, total, left } = await invoke("files", { ...mine.what, from: already });
  if (mine !== listed) return;
  $("next").disabled = false;
  $("list").append(...files.map(file));
  $("shown").textContent = left ? `${number(total - left)} sur ${number(total)}` : "";
  $("next").hidden = !left;
}

const number = (value) => value.toLocaleString("fr-FR");

function file(data) {
  const element = $("file").content.cloneNode(true);
  const find = (selector) => element.querySelector(selector);
  find(".name").textContent = data.name;
  find(".size").textContent = data.size;
  find("small").textContent = data.folder ?? "";
  find(".alert").hidden = !data.note;
  find(".alert :last-child").textContent = data.note ?? "";
  return element;
}

/** Une bande par carte cochée, dans le même ordre, large comme sa part du total. */
function bar(parts) {
  const cards = [...document.querySelectorAll("#rows .row")].filter((card) => parts[card.dataset.rule]);
  $("bar").replaceChildren(
    ...cards.map((card) => {
      const band = document.createElement("span");
      band.dataset.rule = card.dataset.rule;
      band.style.flexGrow = parts[card.dataset.rule];
      return band;
    }),
  );
}

// Une touche maintenue n'active rien : sur « Arrêter », elle relancerait « Analyser »,
// sélectionné juste après.
document.addEventListener("keydown", (event) => {
  if (event.repeat && event.key === "Enter") event.preventDefault();
});

// Recharger la page en plein déplacement ferait perdre son avancement et son rapport.
document.addEventListener("keydown", (event) => {
  const reload = event.key === "F5" || (event.ctrlKey && event.key.toLowerCase() === "r");
  if (reload) event.preventDefault();
});
document.addEventListener("contextmenu", (event) => event.preventDefault());

// Le second clic d'un double-clic tomberait sur un bouton de l'écran suivant.
document.addEventListener(
  "click",
  (event) => {
    if (event.detail > 1 && event.target.closest("button")) event.stopPropagation();
  },
  true,
);

$("stop").addEventListener("click", () => {
  latest++;
  $("stop").disabled = true;
  // Attendu : arrivé après un nouveau clic sur « Analyser », il arrêterait la suivante.
  invoke("stop").finally(home);
});
for (const button of document.querySelectorAll(".again")) button.addEventListener("click", analyse);

$("see").addEventListener("click", () => openList("Fichiers à mettre de côté", { rules: checked() }));
$("confirm-see").addEventListener("click", () => openList("Fichiers à mettre de côté", { plan: frozen }));
$("report-see").addEventListener("click", () => openList("À vérifier", {}));
$("next").addEventListener("click", more);
$("back").addEventListener("click", () => {
  show(place[here]);
  // La ligne a pu être redessinée entre-temps.
  if (listed.opener.isConnected) listed.opener.focus();
});

$("analyse").addEventListener("click", analyse);
$("go").addEventListener("click", confirm);
$("cancel").addEventListener("click", () => {
  abandon();
  show("exam");
  $("go").focus();
});
$("move").addEventListener("click", setAside);
$("finish").addEventListener("click", () => {
  place[here] = here === "aside" ? "aside" : "home";
  show(place[here]);
});
$("to-cleaning").addEventListener("click", () => go("cleaning"));
$("to-aside").addEventListener("click", () => go("aside"));

invoke("notice").then((value) => text($("notice"), value));
// Page rechargée pendant une analyse : elle s'arrête, au lieu de continuer sans être vue.
invoke("stop").finally(home);
