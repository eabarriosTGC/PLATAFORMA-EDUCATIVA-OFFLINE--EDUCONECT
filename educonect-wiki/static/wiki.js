"use strict";
const $ = id => document.getElementById(id);
let archives = [], ready = false, generation = 0;
const format = n => new Intl.NumberFormat("es", {maximumFractionDigits: 2}).format(n / 1048576) + " MiB";
async function get(url) {
  const r = await fetch(url, {cache: "no-store", credentials: "omit"});
  if (!r.ok) throw new Error("HTTP " + r.status);
  return r.json();
}
function render() {
  const filter = $("filter").value.toLocaleLowerCase();
  $("library").replaceChildren();
  for (const a of archives.filter(a => a.name.toLocaleLowerCase().includes(filter))) {
    const card = document.createElement("article");
    const title = document.createElement("h3");
    title.textContent = a.name;
    const info = document.createElement("p");
    info.textContent = format(a.bytes) + " · Archivo detectado";
    const button = document.createElement("button");
    button.textContent = "Consultar metadatos";
    button.disabled = !ready;
    button.addEventListener("click", async () => {
      button.disabled = true;
      try {
        const m = await get("/api/library/" + encodeURIComponent(a.name) + "/metadata");
        info.textContent = format(a.bytes) + " · " + m.articles + " artículos";
      } catch (e) { info.textContent = "No se pudo abrir: " + e.message; }
      finally { button.disabled = !ready; }
    });
    card.append(title, info, button);
    $("library").append(card);
  }
}
function link() {
  const path = $("path").value.trim();
  const valid = ready && $("archive").value && path && new TextEncoder().encode(path).length <= 2048 && path.split("/").every(s => s && s !== "." && s !== ".." && !s.includes("\\"));
  $("open").hidden = !valid;
  $("open").removeAttribute("href");
  if (valid) $("open").href = "/content/" + encodeURIComponent($("archive").value) + "/" + path.split("/").map(encodeURIComponent).join("/");
}
async function refreshStorage(seq) {
  $("disk-total").textContent = $("disk-free").textContent = "—";
  $("disk-meter").hidden = true;
  $("disk-status").textContent = "Consultando almacenamiento…";
  try {
    const d = await get("/api/storage");
    if (seq !== generation) return;
    const values = [d.total_bytes, d.free_bytes, d.available_bytes];
    if (!values.every(n => Number.isSafeInteger(n) && n >= 0) ||
        !d.total_bytes || d.available_bytes > d.free_bytes || d.free_bytes > d.total_bytes) {
      throw new Error("Capacidad inválida");
    }
    $("disk-total").textContent = format(d.total_bytes);
    $("disk-free").textContent = format(d.available_bytes);
    $("disk-meter").value = 100 * (1 - d.free_bytes / d.total_bytes);
    $("disk-meter").hidden = false;
    $("disk-status").textContent = d.available_bytes < 64 * 1048576 ?
      "Espacio disponible inferior a la reserva de importación." : "Capacidad consultada.";
  } catch (e) {
    if (seq === generation) $("disk-status").textContent = "Almacenamiento no disponible: " + e.message;
  }
}
async function refresh() {
  const seq = ++generation;
  void refreshStorage(seq);
  ready = false; archives = []; render(); link();
  $("archive").replaceChildren();
  $("count").textContent = $("size").textContent = "—";
  $("engine").textContent = "Comprobando motor…";
  $("status").textContent = "Cargando inventario…";
  try {
    const [health, list] = await Promise.all([get("/health"), get("/api/library")]);
    if (seq !== generation) return;
    if (!Array.isArray(list) || !list.every(a => typeof a.name === "string" && Number.isSafeInteger(a.bytes) && a.bytes >= 0)) throw new Error("Inventario inválido");
    ready = health.reader === "article_json";
    archives = list;
    $("engine").textContent = ready ? "Motor de lectura disponible" : "Modo inventario: motor ZIM no disponible";
    $("count").textContent = String(list.length);
    $("size").textContent = format(list.reduce((sum,a) => sum + a.bytes, 0));
    for (const a of list) {
      const opt = document.createElement("option");
      opt.value = opt.textContent = a.name;
      $("archive").append(opt);
    }
    $("status").textContent = list.length ? "Inventario actualizado." : "No hay archivos ZIM.";
    render(); link();
  } catch (e) {
    if (seq !== generation) return;
    $("engine").textContent = "Estado no confirmado";
    $("status").textContent = "No se pudo cargar: " + e.message;
  }
}
$("refresh").addEventListener("click", refresh);
$("filter").addEventListener("input", render);
$("archive").addEventListener("change", link);
$("path").addEventListener("input", link);
refresh();
