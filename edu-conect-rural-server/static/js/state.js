/* js/state.js — Estado global y pub/sub simple */

// S14: la identidad sale de la sesión abierta por el login, no del nombre libre
// de `localStorage`. Una pestaña nueva (tablet compartida) empieza sin nadie.
var sesionInicial = typeof leerSesionEstudiante === 'function' ? leerSesionEstudiante() : null;

var AppState = {
  usuario: sesionInicial ? sesionInicial.nombre : '',
  cuenta: sesionInicial ? sesionInicial.usuario : '',
  isTeacher: false,
  activeView: 'dashboard',
  activeCategory: null,
  cursos: [],
  libros: [],
  videos: [],
  multimedia: [],
  todosModulos: [],
  progreso: [],
  loading: true
};

var listeners = [];

function onStateChange(fn) {
  listeners.push(fn);
}

function notifyState() {
  listeners.forEach(function(fn) { fn(AppState); });
}

function setView(view) {
  // Update sidebar active state
  document.querySelectorAll('#sidebar a[data-view]').forEach(function(el) {
    el.classList.remove('active');
  });
  document.querySelectorAll('#sidebar a[data-cat]').forEach(function(el) {
    el.classList.remove('active');
  });

  // Handle the fixed "Inicio" button separately
  var inicioBtn = document.getElementById('sidebar-inicio-btn');
  if (inicioBtn) {
    if (view === 'dashboard') {
      inicioBtn.classList.add('active');
    } else {
      inicioBtn.classList.remove('active');
    }
  }

  // Also handle regular data-view links (legacy support)
  if (view === 'dashboard') {
    var dashLink = document.querySelector('#sidebar a[data-view="dashboard"]');
    if (dashLink) dashLink.classList.add('active');
  } else {
    var viewLink = document.querySelector('#sidebar a[data-view="' + view + '"]');
    if (viewLink) viewLink.classList.add('active');
  }

  AppState.activeView = view;
  AppState.activeCategory = null;

  // Show/hide sections
  document.querySelectorAll('.view-section').forEach(function(el) {
    el.classList.add('view-hidden');
  });
  var target = document.getElementById('view-' + view);
  if (target) target.classList.remove('view-hidden');

  notifyState();
}

// Mapping: sidebar label → data category slug
var CATEGORY_MAP = {
  'Ciencias y Naturaleza': 'ciencias',
  'Comunidad y Sociedad': 'cultura',
  'Lenguajes': 'lenguaje',
  'Lógica': 'matematicas',
  'Cuerpo y Expresión': 'juegos',
  'Tecnología': 'tecnologia',
  'Transversales': 'emprendimiento'
};

// Reverse lookup: data slug → sidebar label (for highlighting)
function getCategoryLabel(slug) {
  for (var label in CATEGORY_MAP) {
    if (CATEGORY_MAP[label] === slug) return label;
  }
  return null;
}

function setCategory(cat) {
  // Translate UI label to data slug if mapping exists
  var dataCat = CATEGORY_MAP[cat] || cat;
  AppState.activeCategory = dataCat;

  // Update sidebar active state
  document.querySelectorAll('#sidebar a[data-view]').forEach(function(el) {
    el.classList.remove('active');
  });
  document.querySelectorAll('#sidebar a[data-cat]').forEach(function(el) {
    if (el.getAttribute('data-cat') === cat) {
      el.classList.add('active');
    } else {
      el.classList.remove('active');
    }
  });

  // Inicio button loses active when viewing a category
  var inicioBtn = document.getElementById('sidebar-inicio-btn');
  if (inicioBtn) inicioBtn.classList.remove('active');

  AppState.activeView = 'cursos';
  document.querySelectorAll('.view-section').forEach(function(el) {
    el.classList.add('view-hidden');
  });
  var target = document.getElementById('view-cursos');
  if (target) target.classList.remove('view-hidden');

  notifyState();
}

/* ── Login y sesión del alumno (S14) ───────────────────────────────────
   El modal "¿Quién está aprendiendo?" deja de pedir un nombre a mano: ahora
   entra con usuario y contraseña, o crea la cuenta. El token queda en
   `sessionStorage` (ver js/api.js) y la identidad que muestra la pantalla sale
   de la respuesta del login.

   `js/dashboard.js` escucha `submit` en este mismo formulario y tomaba el texto
   escrito como identidad; el listener de captura de abajo lo intercepta para
   que la identidad sólo pueda venir de la sesión. */
var EduconectLogin = (function () {
  var ocupado = false;

  function q(id) { return document.getElementById(id); }
  function valor(id) { var el = q(id); return el ? String(el.value || '') : ''; }

  function pintarError(mensaje) {
    var caja = q('student-profile-error');
    if (!caja) return;
    caja.textContent = mensaje || '';
    caja.style.display = mensaje ? 'block' : 'none';
  }

  function actualizarSaludo() {
    var saludo = q('greeting-text');
    if (!saludo) return;
    saludo.textContent = AppState.usuario ? '¡Hola, ' + AppState.usuario + '!' : '¡Hola, Estudiante!';
  }

  function actualizarBotonSalir() {
    var salir = q('student-profile-logout');
    if (salir) salir.style.display = leerSesionEstudiante() ? '' : 'none';
  }

  function mostrarPestana(nombre) {
    var esLogin = nombre !== 'registro';
    ['login', 'registro'].forEach(function (cual) {
      var panel = q('student-pane-' + cual);
      var tab = q('student-tab-' + cual);
      var activo = (cual === 'login') === esLogin;
      if (panel) panel.hidden = !activo;
      if (tab) {
        tab.setAttribute('aria-selected', activo ? 'true' : 'false');
        tab.tabIndex = activo ? 0 : -1;
      }
    });
    var boton = q('student-profile-submit');
    if (boton) boton.textContent = esLogin ? 'Entrar' : 'Guardar nombre';
    actualizarBotonSalir();
    pintarError('');
  }

  function prellenar() {
    var sesion = leerSesionEstudiante();
    var pista = '';
    try { pista = localStorage.getItem(PISTA_NOMBRE_KEY) || ''; } catch (e) { pista = ''; }
    var nombre = q('student-profile-name');
    var usuario = q('student-login-usuario');
    if (nombre && !nombre.value) nombre.value = (sesion && sesion.nombre) || pista;
    if (usuario && !usuario.value) usuario.value = (sesion && sesion.usuario) || '';
  }

  function bloquear(boton, texto) {
    ocupado = true;
    if (boton) { boton.disabled = true; boton.textContent = texto; }
  }

  function liberar(boton, texto) {
    ocupado = false;
    if (boton) { boton.disabled = false; boton.textContent = texto; }
  }

  function cerrarModal() {
    var modal = q('student-profile-modal');
    if (modal) modal.classList.remove('visible');
  }

  function refrescarProgreso() {
    if (typeof getProgreso !== 'function') return;
    if (!AppState.usuario) {
      AppState.progreso = [];
      notifyState();
      return;
    }
    getProgreso(AppState.usuario).then(function (datos) {
      AppState.progreso = datos || [];
      notifyState();
    }).catch(function () {
      AppState.progreso = [];
      notifyState();
    });
  }

  function aplicarSesion(respuesta) {
    guardarSesionEstudiante(respuesta);
    // S14: el nombre visible es el que devolvió el servidor.
    AppState.usuario = respuesta.nombre || respuesta.usuario || '';
    AppState.cuenta = respuesta.usuario || '';
    actualizarSaludo();
    actualizarBotonSalir();
    refrescarProgreso();
  }

  function limpiarRegistro() {
    ['student-registro-usuario', 'student-registro-password', 'student-registro-grado', 'student-profile-name'].forEach(function (id) {
      var campo = q(id);
      if (campo) campo.value = '';
    });
    var idioma = q('student-registro-idioma');
    if (idioma) idioma.value = '';
  }

  function entrar(boton) {
    var usuario = valor('student-login-usuario').trim();
    var password = valor('student-login-password');
    if (!usuario || !password) {
      pintarError('Escribe tu usuario y tu contraseña.');
      return;
    }
    bloquear(boton, 'Entrando…');
    loginEstudiante(usuario, password).then(function (respuesta) {
      aplicarSesion(respuesta);
      liberar(boton, 'Entrar');
      var clave = q('student-login-password');
      if (clave) clave.value = '';
      cerrarModal();
      notifyState();
    }).catch(function (error) {
      liberar(boton, 'Entrar');
      // Tablet compartida: una contraseña escrita no puede quedar en pantalla
      // después de un intento fallido (hallazgo R1-001).
      var clave = q('student-login-password');
      if (clave) {
        clave.value = '';
        clave.focus();
      }
      pintarError((error && error.message) || 'No se pudo entrar. Intenta de nuevo.');
    });
  }

  function crearCuenta(boton) {
    var datos = {
      usuario: valor('student-registro-usuario').trim(),
      nombre: valor('student-profile-name').trim().replace(/\s+/g, ' '),
      password: valor('student-registro-password'),
      grado: valor('student-registro-grado').trim(),
      idioma: valor('student-registro-idioma').trim()
    };
    if (!datos.usuario || !datos.nombre || !datos.password) {
      pintarError('Completa usuario, nombre y contraseña.');
      return;
    }
    if (datos.nombre.length < 2) {
      pintarError('Escribe un nombre de al menos 2 caracteres.');
      return;
    }
    if (datos.password.length < 4) {
      pintarError('La contraseña debe tener al menos 4 caracteres.');
      return;
    }
    bloquear(boton, 'Creando cuenta…');
    registrarEstudiante(datos).then(function () {
      // Recién creada la cuenta, la sesión se abre con el mismo login de siempre.
      return loginEstudiante(datos.usuario, datos.password);
    }).then(function (respuesta) {
      aplicarSesion(respuesta);
      liberar(boton, 'Guardar nombre');
      limpiarRegistro();
      cerrarModal();
      notifyState();
    }).catch(function (error) {
      liberar(boton, 'Guardar nombre');
      // Misma razón que en el login: la contraseña no queda en pantalla.
      var clave = q('student-registro-password');
      if (clave) clave.value = '';
      pintarError((error && error.message) || 'No se pudo crear la cuenta.');
    });
  }

  function enviar() {
    if (ocupado) return;
    var registro = q('student-pane-registro');
    if (registro && !registro.hidden) {
      crearCuenta(q('student-profile-submit'));
    } else {
      entrar(q('student-profile-submit'));
    }
  }

  function salir() {
    cerrarSesionEstudiante();
    AppState.usuario = '';
    AppState.cuenta = '';
    AppState.progreso = [];
    actualizarSaludo();
    limpiarRegistro();
    notifyState();
    abrir('', 'login');
  }

  function abrir(mensaje, pestana) {
    var modal = q('student-profile-modal');
    if (!modal) return;
    mostrarPestana(pestana || 'login');
    if (mensaje) pintarError(mensaje);
    modal.classList.add('visible');
    // Después del abridor heredado de js/dashboard.js, que limpia el nombre
    // visible al abrir; aquí solo se rellena lo que esté vacío y se enfoca.
    setTimeout(function () {
      prellenar();
      var campo = pestana === 'registro' ? q('student-profile-name') : q('student-login-usuario');
      if (campo) campo.focus();
    }, 0);
  }

  function iniciar() {
    var form = q('student-profile-form');
    if (!form) return;

    // Corta el `submit` heredado de js/dashboard.js antes de que escriba la
    // identidad a mano (S14). También cubre el Enter que envía el formulario.
    document.addEventListener('submit', function (evento) {
      if (evento.target !== form) return;
      evento.preventDefault();
      evento.stopPropagation();
      enviar();
    }, true);

    ['login', 'registro'].forEach(function (cual) {
      var tab = q('student-tab-' + cual);
      if (!tab) return;
      tab.addEventListener('click', function () { mostrarPestana(cual); });
      tab.addEventListener('keydown', function (evento) {
        if (evento.key !== 'ArrowLeft' && evento.key !== 'ArrowRight') return;
        evento.preventDefault();
        mostrarPestana(cual === 'login' ? 'registro' : 'login');
      });
    });

    var boton = q('student-profile-submit');
    if (boton) boton.addEventListener('click', enviar);

    var salirBtn = q('student-profile-logout');
    if (salirBtn) salirBtn.addEventListener('click', salir);

    var abrirBtn = q('student-profile-btn');
    if (abrirBtn) abrirBtn.addEventListener('click', function () { abrir('', 'login'); });

    ['student-login-usuario', 'student-login-password', 'student-registro-password'].forEach(function (id) {
      var campo = q(id);
      if (!campo) return;
      campo.addEventListener('keydown', function (evento) {
        if (evento.key === 'Enter') { evento.preventDefault(); enviar(); }
      });
    });

    mostrarPestana('login');
    actualizarSaludo();
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', iniciar);
  } else {
    iniciar();
  }

  return { abrir: abrir, salir: salir };
})();

/** Abre el modal de login del alumno (lo usa js/quizzes-estudiante.js en un 401). */
function abrirLoginEstudiante(mensaje) {
  EduconectLogin.abrir(mensaje || '', 'login');
}
