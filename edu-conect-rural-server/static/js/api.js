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

/* ── Sesión del estudiante (S14, R3-001) ────────────────────────────────
   La tablet del aula es compartida: el token vive en `sessionStorage`, así
   que al cerrar la pestaña la sesión muere. `localStorage` guarda solo el
   nombre visible como pista para prellenar el formulario: nunca decide
   quién es el alumno ni se usa como identidad.

   R3-001: hay navegadores que no dejan escribir `sessionStorage` (modo
   privado, cookies de terceros, cuota llena). Cuando eso pasa la sesión
   vive en memoria mientras la página siga abierta, para que entrar sirva
   de algo en la pantalla actual; el token nunca se escribe en
   `localStorage`, nunca se muestra y quien entró tiene que saber que al
   recargar tendrá que entrar otra vez. */
var SESION_TOKEN_KEY = 'educonect_estudiante_token';
var SESION_NOMBRE_KEY = 'educonect_estudiante_nombre';
var SESION_USUARIO_KEY = 'educonect_estudiante_usuario';
var AVISO_CLAVE_KEY = 'educonect_estudiante_debe_cambiar';
var PISTA_NOMBRE_KEY = 'educonect_estudiante';

/** Copia en memoria de la sesión cuando el navegador bloquea el storage. */
var sesionEnMemoria = null;

function leerSesionEstudiante() {
  try {
    var token = sessionStorage.getItem(SESION_TOKEN_KEY);
    if (token) {
      return {
        token: token,
        nombre: sessionStorage.getItem(SESION_NOMBRE_KEY) || '',
        usuario: sessionStorage.getItem(SESION_USUARIO_KEY) || ''
      };
    }
  } catch (e) { /* storage bloqueado: se usa la copia en memoria */ }
  if (sesionEnMemoria) {
    return {
      token: sesionEnMemoria.token,
      nombre: sesionEnMemoria.nombre,
      usuario: sesionEnMemoria.usuario
    };
  }
  return null;
}

function tokenEstudiante() {
  var sesion = leerSesionEstudiante();
  return sesion ? sesion.token : '';
}

/**
 * Abre la sesión en el cliente.
 *
 * Devuelve `{token, nombre, usuario, almacenada}`. `almacenada: false` es la
 * única señal honesta de que la sesión NO sobrevive a recargar la página:
 * quien la reciba tiene que decirlo en pantalla y nunca dar por guardada una
 * sesión que solo vive en memoria.
 */
function guardarSesionEstudiante(respuesta) {
  if (!respuesta || !respuesta.token) return null;
  var sesion = {
    token: respuesta.token,
    nombre: respuesta.nombre || respuesta.usuario || '',
    usuario: respuesta.usuario || ''
  };
  // R3-001: la copia en memoria se guarda siempre; el storage puede fallar.
  sesionEnMemoria = sesion;
  var almacenada = false;
  try {
    sessionStorage.setItem(SESION_TOKEN_KEY, sesion.token);
    sessionStorage.setItem(SESION_NOMBRE_KEY, sesion.nombre);
    sessionStorage.setItem(SESION_USUARIO_KEY, sesion.usuario);
    almacenada = true;
  } catch (e) { /* sin storage: la sesión dura lo que la página */ }
  try {
    // Solo pista de prellenado, no identidad.
    localStorage.setItem(PISTA_NOMBRE_KEY, sesion.nombre);
  } catch (e) { /* sin storage: no hay pista */ }
  // S12: el servidor avisa si la contraseña vigente es de emergencia.
  guardarAvisoCredencial(respuesta.debe_cambiar_password === true);
  return { token: sesion.token, nombre: sesion.nombre, usuario: sesion.usuario, almacenada: almacenada };
}

/**
 * S12 — marca de «contraseña puesta por otra persona».
 * Es un booleano, nunca la contraseña: la clave no se guarda en ningún sitio.
 */
function guardarAvisoCredencial(activo) {
  try {
    if (activo) sessionStorage.setItem(AVISO_CLAVE_KEY, '1');
    else sessionStorage.removeItem(AVISO_CLAVE_KEY);
  } catch (e) { /* sin storage: el aviso dura lo que la página */ }
}

function leerAvisoCredencial() {
  try {
    return sessionStorage.getItem(AVISO_CLAVE_KEY) === '1';
  } catch (e) {
    return false;
  }
}

/**
 * Cierra la sesión y borra las pistas de identidad (R3-002): en una tablet
 * compartida el siguiente alumno no puede encontrar el usuario del anterior
 * escrito en el formulario de entrada.
 */
function cerrarSesionEstudiante() {
  sesionEnMemoria = null;
  try {
    sessionStorage.removeItem(SESION_TOKEN_KEY);
    sessionStorage.removeItem(SESION_NOMBRE_KEY);
    sessionStorage.removeItem(SESION_USUARIO_KEY);
    sessionStorage.removeItem(AVISO_CLAVE_KEY);
  } catch (e) { /* storage bloqueado: no había nada que limpiar */ }
  try {
    localStorage.removeItem(PISTA_NOMBRE_KEY);
  } catch (e) { /* sin storage: no hay pista */ }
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

/* ── Perfil y contraseña propios (T7, T9; S8-S12) ───────────────────────
   Las tres rutas necesitan el token de la sesión abierta. Ninguna devuelve
   `credencial_hash` ni la contraseña: la clave solo viaja del formulario al
   servidor y no se guarda en el cliente. */

function cabecerasSesionEstudiante() {
  var cabeceras = { 'Content-Type': 'application/json' };
  var token = tokenEstudiante();
  if (token) cabeceras.Authorization = 'Bearer ' + token;
  return cabeceras;
}

/** PUT /api/usuarios/me — cada usuario edita su propio perfil (S8, S9). */
function actualizarMiPerfil(datos) {
  var cuerpo = {};
  if (datos) {
    ['nombre', 'grado', 'idioma'].forEach(function (campo) {
      if (datos[campo] !== undefined && datos[campo] !== null && datos[campo] !== '') {
        cuerpo[campo] = datos[campo];
      }
    });
  }
  return peticionJSON('/api/usuarios/me', {
    method: 'PUT',
    headers: cabecerasSesionEstudiante(),
    body: JSON.stringify(cuerpo)
  });
}

/** PUT /api/usuarios/me/credencial — cambio propio con la clave actual (S10). */
function cambiarMiCredencial(actual, nueva) {
  return peticionJSON('/api/usuarios/me/credencial', {
    method: 'PUT',
    headers: cabecerasSesionEstudiante(),
    body: JSON.stringify({ actual: actual, nueva: nueva })
  }).then(function (resultado) {
    // S12: al cambiar la clave, la marca de emergencia se apaga.
    guardarAvisoCredencial(false);
    return resultado;
  }).catch(function (error) {
    if (error && error.status === 401) {
      // Aquí 401 es «la contraseña actual no coincide», no una sesión vencida.
      error.message = 'La contraseña actual no es correcta. Si sigue fallando, vuelve a entrar.';
    }
    throw error;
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
