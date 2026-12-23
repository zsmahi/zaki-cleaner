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
/** L'écran où en est le nettoyage, gardé pendant que « Mis de côté » est affiché. */
let cleaning = "home";

const SCREENS = ["home", "working", "refused", "exam", "aside", "files"];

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
  for (const [id, here] of [["to-cleaning", screen !== "aside"], ["to-aside", screen === "aside"]]) {
    if (here) $(id).setAttribute("aria-current", "page");
    else $(id).removeAttribute("aria-current");
  }
  $(screen).querySelector(screen === "home" ? "#analyse" : "h1").focus();
}

/** Le nettoyage avance. Il ne quitte pas « Mis de côté » à la place de l'utilisateur. */
function reach(screen) {
  cleaning = screen;
  if ($("aside").hidden) show(screen);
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
  const before = exams;
  reach("home");
  const { aside, attention, message, disk } = await invoke("home").catch(() => ({
    message: "Les fichiers déjà mis de côté n’ont pas pu être lus.",
  }));
  ring(disk);
  // Même si une analyse a commencé entre-temps : sinon rien ne dirait ce qui est de côté.
  if (exams === before) held(aside, attention, message);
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
function held(aside, attention, message) {
  for (const alert of document.querySelectorAll(".attention")) alert.hidden = !attention;
  for (const element of document.querySelectorAll(".message")) text(element, message);
  const size = aside && (aside.atLeast ? `${aside.size} au moins` : aside.size);
  text($("held"), size);
  text($("kept-size"), size);
  $("kept").hidden = $("actions").hidden = !aside;
  $("empty").hidden = Boolean(aside || attention || message);
  if (!aside) return;
  const date = new Date(aside.since);
  const format = { day: "numeric", month: "long" };
  if (date.getFullYear() !== new Date().getFullYear()) format.year = "numeric";
  text($("since"), aside.since && `Depuis le ${date.toLocaleDateString("fr-FR", format)}`);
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
  if (result.state === "refused") {
    $("message").textContent = result.message;
    list($("reasons"), result.details);
  }
  reach(result.state);
}

function row(data) {
  const element = $("row").content.cloneNode(true);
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
  find(".row").dataset.rule = data.available ? data.rule : "";
  find(".icon").textContent = ICONS[data.rule] ?? "";
  find("label").textContent = data.name;
  find("label").htmlFor = box.id;
  text(find(".phrase"), data.phrase);
  find(".alert").hidden = !data.alert;
  find(".alert :last-child").textContent = data.alert ?? "";
  find(".size").textContent = data.size ? (data.atLeast ? `${data.size} au moins` : data.size) : "";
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
  held(exam.aside, exam.attention);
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
}

/** La liste affichée : ce qui la désigne, et le bouton qui l'a ouverte. */
let listed;

async function openList(title, what) {
  listed = { what, from: cleaning, opener: document.activeElement };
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
  const cards = [...document.querySelectorAll(".row")].filter((card) => parts[card.dataset.rule]);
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

$("stop").addEventListener("click", () => {
  latest++;
  $("stop").disabled = true;
  // Attendu : arrivé après un nouveau clic sur « Analyser », il arrêterait la suivante.
  invoke("stop").finally(home);
});
for (const button of document.querySelectorAll(".again")) button.addEventListener("click", analyse);

$("see").addEventListener("click", () => openList("Fichiers à mettre de côté", { rules: checked() }));
$("next").addEventListener("click", more);
$("back").addEventListener("click", () => {
  show(listed.from);
  listed.opener.focus();
});

$("analyse").addEventListener("click", analyse);
$("to-cleaning").addEventListener("click", () => show(cleaning));
$("to-aside").addEventListener("click", () => show("aside"));

invoke("notice").then((value) => text($("notice"), value));
// Page rechargée pendant une analyse : elle s'arrête, au lieu de continuer sans être vue.
invoke("stop").finally(home);
