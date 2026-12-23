"use strict";

const { invoke } = window.__TAURI__.core;

// Tout texte venu de Rust passe par `textContent` : jamais lu comme du HTML.
invoke("notice").then((text) => {
  const notice = document.getElementById("notice");
  notice.textContent = text ?? "";
  notice.hidden = !text;
});
