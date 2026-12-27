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
/** Ce que montre la boîte de suppression ouverte. La fermer l'abandonne. */
let deleting = null;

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
  // Jamais de logo : les navigateurs partagent le globe.
  "chrome.cache": "\u{e774}",
  "edge.cache": "\u{e774}",
  "brave.cache": "\u{e774}",
  "opera.cache": "\u{e774}",
  "vivaldi.cache": "\u{e774}",
};
// Cette police n'existe que sous Windows : ailleurs, le nom suffit.
document.documentElement.classList.toggle("no-icons", !navigator.userAgent.includes("Windows"));

function text(element, value) {
  element.textContent = value || ""; // ni « 0 » ni « false » : une description lirait le texte caché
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
  warn({ attention, alerts });
  for (const element of document.querySelectorAll(".message")) text(element, message);
  $("reload").hidden = !message;
  text($("held"), aside?.size);
  text($("kept-size"), aside?.size);
  $("kept").hidden = !aside;
  $("empty").hidden = Boolean(aside || attention || message);
  // Les boutons sont redessinés : la sélection revient au même, sinon au titre.
  const old = $("held-rows").contains(document.activeElement) && document.activeElement;
  $("held-rows").replaceChildren(...(aside?.rows ?? []).map(heldRow));
  if (!old) return;
  const row = old.getAttribute("aria-describedby");
  const same = (button) => !button.hidden && button.className === old.className && button.getAttribute("aria-describedby") === row;
  ([...$("held-rows").querySelectorAll("button")].find(same) ?? $("aside").querySelector("h1")).focus();
}

function warn({ attention, alerts }) {
  if (attention === undefined) return; // aucune réponse : les problèmes connus restent
  for (const alert of document.querySelectorAll(".attention")) alert.hidden = !attention;
  list($("alerts"), alerts ?? []);
}

/** Une mise de côté : sa date, ses fichiers, et de quoi les remettre en place. */
function heldRow(data) {
  const element = $("held-row").content.cloneNode(true);
  const find = (selector) => element.querySelector(selector);
  const title = data.date ? `Mis de côté le ${day(data.date)}` : "Date inconnue";
  find("h2").textContent = title;
  find("h2").id = `held-${data.id}`;
  find(".size").textContent = data.size;
  text(find(".count"), data.deletable && data.files);
  find(".alert").hidden = !data.problem;
  find(".alert :last-child").textContent = data.problem ?? "";
  for (const button of element.querySelectorAll("button")) {
    button.setAttribute("aria-describedby", `held-${data.id}`);
  }
  find(".back").hidden = !data.restorable;
  find(".back").addEventListener("click", () => putBack(data));
  find(".open-deletion").hidden = !data.deletable;
  find(".open-deletion").addEventListener("click", () => askDeletion(data.id, title));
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
async function putBack({ id, browser }) {
  place.cleaning = "home";
  const report = await operate("Remise en place en cours…", "restore", { id }, browser);
  if (report.state === "refused") refuseAside(report);
  else tell(report, "aside");
}

function refuseAside({ message, details }) {
  reach("aside", "aside");
  text($("aside").querySelector(".message"), [message, ...details].join(" "));
  $("reload").hidden = false;
}

/** Fige ce que contient cette mise de côté et ouvre la boîte (ADR 0007). Rien n'est détruit. */
async function askDeletion(id, title) {
  // Rien d'autre ne se clique avant la réponse : la quarantaine sera tenue par la boîte.
  document.body.inert = true;
  exams++; // un accueil encore attendu ne redessine pas les lignes
  if (place.cleaning === "working") {
    latest++; // Rust arrête une analyse en cours
    place.cleaning = "home";
  }
  const plan = await invoke("prepare_deletion", { id }).catch(() => ({
    state: "refused",
    message: "Ces fichiers n’ont pas pu être lus. Rien n’a été supprimé.",
    details: [],
  }));
  document.body.inert = false;
  if ("alerts" in plan) warn(plan);
  if (plan.state === "refused") return refuseAside(plan);
  text($("aside").querySelector(".message"), "");
  $("reload").hidden = true;
  // La sélection y revient à la fermeture.
  $(`held-${id}`).parentElement.querySelector(".open-deletion").focus();
  deleting = plan.id;
  $("deletion-title").textContent = `Supprimer définitivement ${plan.files} (${plan.size} sur le disque)\u{a0}?`;
  $("deletion-from").textContent = `${title}\u{a0}: ${plan.from.join(", ")}.`;
  text($("deletion-linked"), plan.linked);
  text($("deletion-excluded"), plan.excluded);
  text($("deletion-condemned"), plan.condemned);
  $("deletion-condemned").parentElement.hidden = !plan.condemned;
  const { length } = plan.modified;
  const plural = length > 1 ? "s" : "";
  text($("modified-title"), length && `${number(length)}\u{a0}fichier${plural} modifié${plural} depuis l’analyse\u{a0}:`);
  $("modified").replaceChildren(...plan.modified.map(file));
  $("modified").hidden = !length;
  $("deletion-files").hidden = !(length || plan.linked || plan.excluded);
  $("deletion-all").hidden = $("deletion-list").hidden = $("deletion-more").hidden = true;
  $("deletion-see").textContent = plan.count > 1 ? `Voir les ${plan.files}` : "Voir le fichier";
  $("deletion-see").hidden = false;
  $("deletion").showModal();
  $("deletion-files").scrollTop = 0;
  $("keep").focus();
}

/** La liste complète, dans la boîte : la quitter l'abandonnerait. */
async function listDeletion() {
  for (const id of ["deletion-files", "deletion-all", "deletion-list", "deletion-more"]) $(id).hidden = false;
  $("deletion-files").focus();
  $("deletion-see").hidden = true;
  $("deletion-list").replaceChildren();
  listed = { what: { plan: deleting }, rest: $("deletion-files"), list: $("deletion-list"), shown: $("deletion-shown"), next: $("deletion-next") };
  await more();
  $("deletion-all").scrollIntoView({ block: "start" });
}

function abandonDeletion() {
  if (deleting === null) return;
  invoke("abandon", { id: deleting });
  deleting = null;
}

/** Le bouton de la boîte : le seul chemin vers une suppression. */
async function deleteForever() {
  const id = deleting;
  if (id === null) return;
  deleting = null; // fermer la boîte n'abandonne plus
  $("deletion").close();
  place.cleaning = "home";
  const report = await operate("Suppression en cours…", "delete", { id });
  if (report.state === "refused") refuseAside(report);
  else tell(report, "aside", "C’est la place libérée, environ.");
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
  const plan = await invoke("freeze", { rules: checked() }).catch(() => ({
    state: "refused",
    message: "La liste n’a pas pu être préparée. Aucun fichier n’a été touché.",
    details: [],
  }));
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
  const browsers = plan.rows.some((data) => data.browser);
  $("confirm-browsers").hidden = !browsers;
  describe("move", "confirm-browsers", browsers);
  // Avec un navigateur, l'exception est écrite plus haut : rien ne dit ici que tout peut revenir.
  $("confirm-moved").textContent = browsers
    ? "Ces fichiers seront déplacés, pas supprimés."
    : "Ces fichiers seront déplacés, pas supprimés\u{a0}: vous pourrez les remettre en place.";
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
  const report = await operate("Mise de côté en cours…", "set_aside", { id }, !$("confirm-browsers").hidden);
  if (report.state === "refused") refuse("Rien n’a été mis de côté", report);
  else tell(report, "cleaning", LEFT);
}

/** Fait lire la note `by` avec l'élément `id`. Sans `on`, l'attribut part : une note cachée serait lue quand même. */
function describe(id, by, on) {
  if (on) $(id).setAttribute("aria-describedby", by);
  else $(id).removeAttribute("aria-describedby");
}

/** Une opération, de son écran d'avancement à son compte rendu. `browsers` : elle touche au cache d'un navigateur. */
async function operate(title, command, args, browsers = false) {
  latest++; // une analyse en cours est arrêtée par Rust
  $("moving-title").textContent = title;
  $("moving-count").textContent = $("closing").textContent = "";
  $("moving-browsers").hidden = !browsers;
  describe("moving-title", "moving-browsers", browsers);
  $("moving-bar").removeAttribute("value");
  show("moving");
  const timer = setInterval(async () => {
    const { done, total, preparing, closing } = await invoke("moved");
    if (total) {
      $("moving-bar").max = total;
      // Tant que la liste s'écrit, rien ne bouge : une barre à zéro semblerait bloquée.
      if (done || !preparing) $("moving-bar").value = done;
      const count = $("moving-count");
      const text = preparing ? "Préparation…" : `${number(done)} sur ${number(total)}`;
      if (count.textContent !== text) {
        // Lu à voix haute : l'attente, pas chaque nombre.
        count.ariaLive = preparing ? "polite" : "off";
        count.textContent = text;
      }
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
      title: "L’opération s’est interrompue",
      stopped: "Regardez dans « Mis de côté » où en sont les fichiers.",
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
  find(".size").id = `size-${data.rule}`;
  box.setAttribute("aria-describedby", `size-${data.rule} about-${data.rule}`);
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
  listed = { what, opener: document.activeElement, rest: $("list-title"), list: $("list"), shown: $("shown"), next: $("next") };
  $("list-title").textContent = title;
  $("list").replaceChildren();
  $("shown").textContent = "";
  $("list-sizes").hidden = true;
  $("next").hidden = true;
  show("files");
  await more();
}

/** La page suivante, à la suite des autres. */
async function more() {
  const mine = listed;
  const { list, shown, next } = mine;
  const already = list.children.length;
  const selected = document.activeElement === next;
  next.disabled = true;
  const { files, total, left } = await invoke("files", { ...mine.what, from: already });
  if (mine !== listed) return;
  next.disabled = false;
  list.append(...files.map(file));
  // Dans la boîte, le titre dit déjà ce que mesure le total.
  if (files.some(({ size }) => size)) $("list-sizes").hidden = false;
  shown.textContent = left ? `${number(total - left)} sur ${number(total)}` : "";
  next.hidden = !left;
  // Inactif ou caché, le bouton perd la sélection.
  if (selected) (left ? next : mine.rest).focus();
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
  // Le Narrateur lit la ligne d'un trait : une virgule invisible sépare ce qui est affiché.
  for (const part of [data.size && find(".size"), data.folder && find("small"), data.note && find(".alert")]) {
    if (!part) continue;
    const comma = document.createElement("span");
    comma.className = "unseen";
    comma.textContent = ",\u{a0}"; // insécable : une espace simple disparaît, « 1,15 Ko » serait un nombre
    part.before(comma);
  }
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
// sélectionné juste après. Espace agit quand on la relâche : là où l'on a appuyé, ou nulle part.
let spaceOn = null;
document.addEventListener("keydown", (event) => {
  if (event.key === " " && !event.repeat) spaceOn = event.target;
  if (event.repeat && (event.key === "Enter" || (event.key === " " && event.target.closest("button")))) {
    event.preventDefault();
  }
});
document.addEventListener("keyup", (event) => {
  if (event.key !== " ") return;
  if (event.target !== spaceOn && event.target.closest("button")) event.preventDefault();
  spaceOn = null;
});

// Recharger la page en pleine opération ferait perdre son avancement et son rapport.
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
$("deletion-next").addEventListener("click", more);
$("deletion-see").addEventListener("click", listDeletion);
$("delete").addEventListener("click", deleteForever);
// Annuler, Échap ou toute autre fermeture : abandon, sauf après « Supprimer définitivement ».
// Dès le geste : `close` peut arriver une demi-seconde plus tard, et la quarantaine resterait
// tenue ; la boîte suivante est alors peut-être déjà ouverte, et ce n'est pas elle qu'il ferme.
$("keep").addEventListener("click", () => {
  abandonDeletion();
  $("deletion").close();
});
$("deletion").addEventListener("cancel", abandonDeletion);
$("deletion").addEventListener("close", () => {
  if (!$("deletion").open) abandonDeletion();
});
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
$("reload").addEventListener("click", async () => {
  await refresh();
  // Le bouton caché perd la sélection. Une opération a pu commencer entre-temps.
  if (!$("aside").hidden && $("reload").hidden) show("aside");
});
$("finish").addEventListener("click", () => {
  place[here] = here === "aside" ? "aside" : "home";
  show(place[here]);
});
$("to-cleaning").addEventListener("click", () => go("cleaning"));
$("to-aside").addEventListener("click", () => go("aside"));

invoke("notice").then((value) => text($("notice"), value));
// Page rechargée pendant une analyse : elle s'arrête, au lieu de continuer sans être vue.
invoke("stop").finally(home);
