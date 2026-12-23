"use strict";

// Tout texte venu de Rust passe par `textContent` : jamais lu comme du HTML.
const { invoke } = window.__TAURI__.core;
const $ = (id) => document.getElementById(id);

/** Les règles décochées le restent d'une analyse à l'autre. */
const unchecked = new Set();
/** Seule la dernière demande change l'écran ; « Arrêter » en est une. */
let latest = 0;

function text(element, value) {
  element.textContent = value ?? "";
  element.hidden = !value;
}

function show(screen) {
  for (const id of ["home", "working", "refused", "exam"]) $(id).hidden = id !== screen;
  $(screen).querySelector(screen === "home" ? "#analyse" : "h1").focus();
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
  const mine = ++latest;
  show("home");
  const { aside, attention, message } = await invoke("home").catch(() => ({
    message: "Les fichiers déjà mis de côté n’ont pas pu être lus.",
  }));
  if (mine !== latest) return;
  held($("home"), aside, attention);
  text($("home-message"), message);
}

/** « Déjà mis de côté », dans l'accueil comme dans l'examen. */
function held(screen, aside, attention) {
  screen.querySelector(".attention").hidden = !attention;
  const section = screen.querySelector(".held");
  section.hidden = !aside;
  if (!aside) return;
  const date = new Date(aside.since);
  const format = { day: "numeric", month: "long" };
  if (date.getFullYear() !== new Date().getFullYear()) format.year = "numeric";
  text(
    section.querySelector(".since"),
    aside.since && `Depuis le ${date.toLocaleDateString("fr-FR", format)}`,
  );
  section.querySelector(".size").textContent = aside.atLeast ? `${aside.size} au moins` : aside.size;
}

async function analyse() {
  const mine = ++latest;
  $("rule").textContent = $("seen").textContent = "";
  $("stop").disabled = false;
  show("working");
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
  show(result.state);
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
  find("use").setAttribute("href", data.rule === "temp.user" ? "#i-file" : "#i-cache");
  find("label").textContent = data.name;
  find("label").htmlFor = box.id;
  text(find(".phrase"), data.phrase);
  find(".alert").hidden = !data.alert;
  find(".alert span").textContent = data.alert ?? "";
  find(".size").textContent = data.size ? (data.atLeast ? `${data.size} au moins` : data.size) : "";
  return element;
}

async function fill(exam) {
  $("rows").replaceChildren(...exam.rows.map(row));
  $("nothing").hidden = exam.rows.some((data) => data.available);
  text($("other-disk"), exam.otherDisk);

  const { issues } = exam;
  $("issues").hidden = !issues;
  $("issues").open = false;
  if (issues) {
    $("issues").querySelector("summary").textContent = issues.summary;
    list($("issues").querySelector("ul"), issues.details);
    text($("issues").querySelector("p"), issues.more ? `Et ${issues.more} de plus.` : "");
  }

  held($("exam"), exam.aside, exam.attention);
  await total();
}

let asked = 0;

async function total() {
  const mine = ++asked;
  const rules = [...document.querySelectorAll("#rows input:checked")].map((box) => box.value);
  const sum = await invoke("total", { rules });
  // Deux clics rapides : la dernière réponse demandée gagne.
  if (mine !== asked) return;
  $("total").textContent = sum.size;
  $("what").textContent = `${sum.count > 0 ? "vont être mis de côté" : "à mettre de côté"}${sum.atLeast ? ", au minimum" : ""}`;
  $("see").textContent = sum.count > 1 ? `Voir les ${sum.files}` : `Voir le fichier`;
  $("see").hidden = sum.count === 0;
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

$("analyse").addEventListener("click", analyse);

invoke("notice").then((value) => text($("notice"), value));
// Page rechargée pendant une analyse : elle s'arrête, au lieu de continuer sans être vue.
invoke("stop").finally(home);
