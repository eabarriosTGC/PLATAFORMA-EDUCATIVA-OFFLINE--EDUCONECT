/* js/api.js — Funciones de API para EduConect Rural */
var API_BASE = '';

function fetchJSON(url) {
  return fetch(API_BASE + url).then(function(r) {
    if (!r.ok) throw new Error('HTTP ' + r.status);
    return r.json();
  });
}

function getCursos() {
  return fetchJSON('/api/cursos');
}

function getBiblioteca() {
  return fetchJSON('/api/biblioteca');
}

function getVideos() {
  return fetchJSON('/api/videos');
}

function getMultimedia() {
  return fetchJSON('/api/multimedia');
}

function getProgreso(usuario) {
  return fetchJSON('/api/progreso/' + encodeURIComponent(usuario));
}

function saveProgreso(usuario, cursoId, porcentaje) {
  return fetch(API_BASE + '/api/progreso', {
    method: 'POST',
    headers: {'Content-Type': 'application/json'},
    body: JSON.stringify({usuario: usuario, curso_id: cursoId, porcentaje: porcentaje})
  });
}

function buscarAPI(query) {
  if (!query.trim()) return Promise.resolve([]);
  return fetchJSON('/api/buscar?q=' + encodeURIComponent(query) + '&limite=8');
}

/* ── Sesión del estudiante (S14) ────────────────────────────────────────
   La tablet del aula es compartida: el token vive en `sessionStorage`, así
   que al cerrar la pestaña la sesión muere. `localStorage` guarda solo el
   nombre visible como pista para prellenar el formulario: nunca decide
   quién es el alumno ni se usa como identidad. */
var SESION_TOKEN_KEY = 'educonect_estudiante_token';
var SESION_NOMBRE_KEY = 'educonect_estudiante_nombre';
var SESION_USUARIO_KEY = 'educonect_estudiante_usuario';
var PISTA_NOMBRE_KEY = 'educonect_estudiante';

function leerSesionEstudiante() {
  try {
    var token = sessionStorage.getItem(SESION_TOKEN_KEY);
    if (!token) return null;
    return {
      token: token,
      nombre: sessionStorage.getItem(SESION_NOMBRE_KEY) || '',
      usuario: sessionStorage.getItem(SESION_USUARIO_KEY) || ''
    };
  } catch (e) {
    return null;
  }
}

function tokenEstudiante() {
  var sesion = leerSesionEstudiante();
  return sesion ? sesion.token : '';
}

function guardarSesionEstudiante(respuesta) {
  if (!respuesta || !respuesta.token) return null;
  var sesion = {
    token: respuesta.token,
    nombre: respuesta.nombre || respuesta.usuario || '',
    usuario: respuesta.usuario || ''
  };
  try {
    sessionStorage.setItem(SESION_TOKEN_KEY, sesion.token);
    sessionStorage.setItem(SESION_NOMBRE_KEY, sesion.nombre);
    sessionStorage.setItem(SESION_USUARIO_KEY, sesion.usuario);
  } catch (e) { /* modo privado sin storage: la sesión dura lo que la página */ }
  try {
    // Solo pista de prellenado, no identidad.
    localStorage.setItem(PISTA_NOMBRE_KEY, sesion.nombre);
  } catch (e) { /* sin storage: no hay pista */ }
  return sesion;
}

function cerrarSesionEstudiante() {
  try {
    sessionStorage.removeItem(SESION_TOKEN_KEY);
    sessionStorage.removeItem(SESION_NOMBRE_KEY);
    sessionStorage.removeItem(SESION_USUARIO_KEY);
  } catch (e) { /* nada que limpiar */ }
}

/** Petición JSON que conserva el mensaje de error del servidor y su estado. */
function peticionJSON(url, opciones) {
  return fetch(API_BASE + url, opciones || {}).then(function (r) {
    return r.json().catch(function () { return {}; }).then(function (cuerpo) {
      if (!r.ok) {
        var error = new Error(cuerpo.error || ('No se pudo completar la operación (HTTP ' + r.status + ')'));
        error.status = r.status;
        throw error;
      }
      return cuerpo;
    });
  });
}

/** POST /api/login — entra con usuario y contraseña (S3). */
function loginEstudiante(usuario, password) {
  return peticionJSON('/api/login', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ usuario: usuario, password: password })
  });
}

/** POST /api/usuarios — el alumno se crea su propia cuenta (S3). */
function registrarEstudiante(datos) {
  return peticionJSON('/api/usuarios', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({
      usuario: datos.usuario,
      nombre: datos.nombre,
      password: datos.password,
      grado: datos.grado || null,
      idioma: datos.idioma || null
    })
  });
}

/** Clave de idempotencia para el envío de un intento (S13). */
function nuevaClaveIdempotencia() {
  if (window.crypto && typeof window.crypto.randomUUID === 'function') {
    return window.crypto.randomUUID();
  }
  // Fallback para navegadores viejos: distingue envíos, no es criptográfico.
  var aleatorio = Math.random().toString(36).slice(2, 10);
  return 'cli-' + Date.now().toString(36) + '-' + aleatorio + '-' + aleatorio.length;
}
