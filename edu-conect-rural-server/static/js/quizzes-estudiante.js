(function () {
  'use strict';
  var catalogo = document.getElementById('quiz-catalog');
  var player = document.getElementById('quiz-player');
  if (!catalogo || !player) return;

  function texto(valor) {
    var nodo = document.createElement('div');
    nodo.textContent = valor == null ? '' : String(valor);
    return nodo.innerHTML;
  }
  function atributo(valor) {
    return String(valor == null ? '' : valor).replace(/[&<>"']/g, function (c) {
      return { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c];
    });
  }
  function api(ruta, opciones) {
    return fetch(ruta, opciones).then(function (r) {
      return r.json().catch(function () { return {}; }).then(function (body) {
        if (!r.ok) {
          var error = new Error(body.error || 'No se pudo completar la operación');
          error.status = r.status;
          throw error;
        }
        return body;
      });
    });
  }
  /** Abre el login del alumno (js/state.js) si está disponible. */
  function pedirLogin(mensaje) {
    if (typeof abrirLoginEstudiante === 'function') abrirLoginEstudiante(mensaje);
  }
  function cabecerasSesion() {
    var cabeceras = { 'Content-Type': 'application/json' };
    var token = typeof tokenEstudiante === 'function' ? tokenEstudiante() : '';
    if (token) cabeceras.Authorization = 'Bearer ' + token;
    return cabeceras;
  }
  function claveIdempotencia() {
    if (typeof nuevaClaveIdempotencia === 'function') return nuevaClaveIdempotencia();
    return 'cli-' + Date.now().toString(36) + '-' + Math.random().toString(36).slice(2, 10);
  }
  /** Aviso en el propio cuestionario: sin sesión, el intento no se guarda (S13). */
  function avisarSesion() {
    if (document.getElementById('quiz-sesion-aviso')) return;
    var aviso = document.createElement('div');
    aviso.id = 'quiz-sesion-aviso';
    aviso.className = 'quiz-session-warning';
    aviso.setAttribute('role', 'alert');
    aviso.innerHTML = '<p>Necesitas entrar con tu usuario y contraseña para guardar tu intento. ' +
      'Tu sesión no está abierta o se cerró.</p>' +
      '<button class="quiz-primary" id="quiz-sesion-entrar" type="button">Entrar de nuevo</button>';
    player.insertBefore(aviso, player.firstChild);
    var boton = document.getElementById('quiz-sesion-entrar');
    if (boton) boton.onclick = function () {
      pedirLogin('Entra con tu usuario y contraseña para guardar tu intento.');
    };
  }
  /**
   * R3-004: si el envío sale bien, el aviso de «tu sesión no está abierta» ya no
   * dice la verdad: se retira para que el resultado no siga afirmándolo.
   */
  function quitarAvisoSesion() {
    var aviso = document.getElementById('quiz-sesion-aviso');
    if (aviso && typeof aviso.remove === 'function') aviso.remove();
  }
  /**
   * S17: el docente dejó la actividad en un solo intento y ya se usó. No es una
   * caída de red: se muestra el mensaje del servidor tal cual y se cierra el
   * formulario sin ofrecer «Intentar de nuevo», porque volvería a fallar.
   */
  function avisarSinIntentos(mensaje) {
    var form = document.getElementById('quiz-form');
    if (!form) {
      alert(mensaje);
      return;
    }
    form.querySelectorAll('input,select,button').forEach(function (n) { n.disabled = true; });
    form.insertAdjacentHTML('beforeend', '<div class="quiz-result"><strong>' +
      texto(mensaje || 'Ya no te quedan intentos en esta actividad') + '</strong>' +
      '<div class="quiz-actions" style="justify-content:center">' +
      '<button class="quiz-secondary" id="quiz-finish" type="button">Volver al catálogo</button></div></div>');
    document.getElementById('quiz-finish').onclick = mostrarCatalogo;
  }
  function mostrarCatalogo() {
    generacion++;
    entregaPendiente = null;
    player.hidden = true;
    catalogo.hidden = false;
    catalogo.innerHTML = '<div class="empty-state">Cargando cuestionarios…</div>';
    api('/api/quizzes').then(function (items) {
      document.getElementById('badge-quizzes').textContent = items.length;
      document.getElementById('qa-quizzes-count').textContent = items.length;
      if (!items.length) {
        catalogo.innerHTML = '<div class="empty-state">El profesor todavía no ha creado cuestionarios.</div>';
        return;
      }
      catalogo.innerHTML = items.map(function (q) {
        return '<article class="quiz-card-student" data-quiz="' + q.id + '" tabindex="0" role="button">' +
          '<span class="quiz-topic">' + texto(q.tema) + '</span><h3>' + texto(q.titulo) + '</h3>' +
          '<p>' + texto(q.descripcion || 'Actividad de práctica') + '</p>' +
          '<small>' + q.total_preguntas + ' pregunta' + (q.total_preguntas === 1 ? '' : 's') + '</small></article>';
      }).join('');
      catalogo.querySelectorAll('[data-quiz]').forEach(function (card) {
        function abrir() { cargar(Number(card.dataset.quiz)); }
        card.onclick = abrir;
        card.onkeydown = function (e) { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); abrir(); } };
      });
    }).catch(function (e) { catalogo.innerHTML = '<div class="empty-state">' + texto(e.message) + '</div>'; });
  }
  function campoPregunta(q, i) {
    var nombre = 'quiz-q-' + i;
    if (q.type === 'choice' || q.type === 'truefalse') {
      return '<div class="quiz-answers">' + q.options.map(function (o, n) {
        return '<label class="quiz-answer"><input type="radio" name="' + nombre + '" value="' + n + '"><span>' + texto(o) + '</span></label>';
      }).join('') + '</div>';
    }
    if (q.type === 'multi') {
      return '<div class="quiz-answers">' + q.options.map(function (o, n) {
        return '<label class="quiz-answer"><input type="checkbox" name="' + nombre + '" value="' + n + '"><span>' + texto(o) + '</span></label>';
      }).join('') + '</div>';
    }
    if (q.type === 'order') {
      return '<div class="quiz-answers">' + q.items.map(function (_, pos) {
        return '<label class="quiz-order-row"><strong>' + (pos + 1) + '.</strong><select name="' + nombre + '"><option value="">Selecciona…</option>' + q.items.map(function (item) { return '<option value="' + atributo(item) + '">' + texto(item) + '</option>'; }).join('') + '</select></label>';
      }).join('') + '</div>';
    }
    var tipo = q.type === 'numeric' ? 'number' : 'text';
    var limites = q.type === 'numeric' ? ' step="any" min="' + q.min + '" max="' + q.max + '"' : '';
    return '<input class="quiz-text-answer" name="' + nombre + '" type="' + tipo + '"' + limites + ' autocomplete="off">';
  }
  // Clave de idempotencia del intento en curso: se genera UNA sola vez al abrir la
  // actividad y se reutiliza en cada reenvío, de modo que un reintento tras una
  // respuesta perdida no cree un segundo intento (S13). «Intentar de nuevo» vuelve a
  // llamar a cargar(), que genera clave nueva: eso es un intento distinto y deliberado.
  var claveIntentoActual = null;
  var entregaPendiente = null;
  var generacion = 0;
  function cargar(id) {
    var carga = ++generacion;
    entregaPendiente = null;
    claveIntentoActual = claveIdempotencia();
    catalogo.hidden = true;
    player.hidden = false;
    player.innerHTML = '<div class="empty-state">Preparando actividad…</div>';
    api('/api/quizzes/' + id + '/jugar').then(function (quiz) {
      if (carga !== generacion) return;
      player.innerHTML = '<button class="quiz-secondary" id="quiz-back" type="button">← Volver</button>' +
        '<h2>' + texto(quiz.titulo) + '</h2><p>' + texto(quiz.descripcion) + '</p><form id="quiz-form">' +
        quiz.preguntas.map(function (q, i) { return '<section class="quiz-question" data-question="' + i + '"><h3>' + (i + 1) + '. ' + texto(q.text) + '</h3>' + campoPregunta(q, i) + '</section>'; }).join('') +
        '<div class="quiz-actions"><button class="quiz-primary" type="submit">Calificar actividad</button></div></form>';
      document.getElementById('quiz-back').onclick = mostrarCatalogo;
      document.getElementById('quiz-form').onsubmit = function (e) { e.preventDefault(); enviar(quiz); };
    }).catch(function (e) { if (carga !== generacion) return; player.innerHTML = '<button class="quiz-secondary" id="quiz-back">← Volver</button><div class="empty-state">' + texto(e.message) + '</div>'; document.getElementById('quiz-back').onclick = mostrarCatalogo; });
  }
  function respuestas(quiz) {
    return quiz.preguntas.map(function (q, i) {
      var nombre = 'quiz-q-' + i;
      if (q.type === 'multi') return Array.from(player.querySelectorAll('[name="' + nombre + '"]:checked')).map(function (n) { return Number(n.value); });
      if (q.type === 'order') return Array.from(player.querySelectorAll('[name="' + nombre + '"]')).map(function (n) { return n.value; });
      var marcado = player.querySelector('[name="' + nombre + '"]:checked');
      if (q.type === 'choice' || q.type === 'truefalse') return marcado ? Number(marcado.value) : null;
      var entrada = player.querySelector('[name="' + nombre + '"]');
      if (q.type === 'numeric') return entrada && entrada.value !== '' ? Number(entrada.value) : null;
      return entrada ? entrada.value : '';
    });
  }
  function enviar(quiz) {
    var boton = player.querySelector('[type="submit"]');
    if (!boton || boton.disabled) return;
    var token = typeof tokenEstudiante === 'function' ? tokenEstudiante() : '';
    if (!token) {
      avisarSesion();
      pedirLogin('Entra antes de enviar la actividad.');
      return;
    }
    if (entregaPendiente && entregaPendiente.token !== token) {
      alert('La sesión cambió. Por seguridad, vuelve al catálogo y abre la actividad de nuevo.');
      return;
    }
    if (!entregaPendiente) {
      entregaPendiente = {
        token: token,
        cuerpo: JSON.stringify({ respuestas: respuestas(quiz), clave_idempotencia: claveIntentoActual || claveIdempotencia() })
      };
    }
    var envio = generacion;
    var formActual = document.getElementById('quiz-form');
    formActual.querySelectorAll('input,select').forEach(function(n) { n.disabled = true; });
    boton.disabled = true;
    boton.textContent = 'Calificando…';
    function sigueVigente() {
      return envio === generacion && token === (typeof tokenEstudiante === 'function' ? tokenEstudiante() : '');
    }
    // La clave hace que un reenvío (o un reintento sin red) no cree otro intento.
    api('/api/quizzes/' + quiz.id + '/responder', {
      method: 'POST',
      headers: cabecerasSesion(),
      body: entregaPendiente.cuerpo
    })
      .then(function (resultado) {
        if (!sigueVigente()) return;
        entregaPendiente = null;
        var pendiente = document.getElementById('quiz-envio-pendiente');
        if (pendiente) pendiente.remove();
        // R3-004: el envío salió, así que el aviso de sesión cerrada ya no aplica.
        quitarAvisoSesion();
        // R3-003: un 200 no siempre significa «guardado». El servidor contesta
        // `persistido: false` (con su `motivo`) cuando calificó pero no registró
        // nada: sesión del admin del dispositivo, o un cuestionario sin
        // preguntas. Ahí no se toca el último intento local ni se presenta el
        // resultado como evidencia guardada, porque no lo es.
        var persistido = resultado.persistido === true;
        if (persistido) { cargarHistorial(false); actualizarInicio(); }
        var motivo = typeof resultado.motivo === 'string' ? resultado.motivo : '';
        // S18: si el docente no habilitó «mostrar respuestas correctas», el
        // servidor manda `detalle` vacío. Entonces se muestra el puntaje y la
        // línea de «N de M correctas», sin pintar ninguna pregunta.
        var detalle = Array.isArray(resultado.detalle) ? resultado.detalle : [];
        player.querySelectorAll('[data-question]').forEach(function (n, i) {
          if (i >= detalle.length) return;
          n.classList.add(detalle[i] ? 'quiz-correct' : 'quiz-wrong');
        });
        var form = document.getElementById('quiz-form');
        form.querySelectorAll('input,select,button').forEach(function (n) { n.disabled = true; });
        // El aviso va ARRIBA del puntaje: el número se ve, pero nadie puede
        // confundirlo con un intento que quedó a su nombre.
        var marcaSinGuardar = persistido ? '' :
          '<p class="quiz-sin-registro-aviso" role="status"><strong>Este intento no quedó guardado.</strong> ' +
          texto(motivo || 'El servidor lo calificó pero no lo registró a tu nombre.') + '</p>';
        form.insertAdjacentHTML('beforeend', '<div class="quiz-result' + (persistido ? '' : ' quiz-result-sin-registro') + '">' + marcaSinGuardar + '<div class="quiz-score">' + resultado.porcentaje + '%</div><strong>' + resultado.correctas + ' de ' + resultado.total + ' correctas</strong><div class="quiz-actions" style="justify-content:center"><button class="quiz-primary" id="quiz-retry" type="button">Intentar de nuevo</button><button class="quiz-secondary" id="quiz-finish" type="button">Volver al catálogo</button></div></div>');
        document.getElementById('quiz-retry').onclick = function () { cargar(quiz.id); };
        document.getElementById('quiz-finish').onclick = mostrarCatalogo;
      })
      .catch(function (e) {
        if (!sigueVigente()) return;
        boton.disabled = false;
        boton.textContent = 'Calificar actividad';
        if (e && e.status === 401) {
          avisarSesion();
          pedirLogin('Tu sesión se cerró o no has entrado. Entra de nuevo para guardar tu intento.');
          return;
        }
        if (e && e.status === 409) {
          avisarSinIntentos(e.message);
          return;
        }
        boton.textContent = 'Reintentar el mismo envío';
        var aviso = document.getElementById('quiz-envio-pendiente');
        if (!aviso) {
          aviso = document.createElement('p');
          aviso.id = 'quiz-envio-pendiente';
          aviso.setAttribute('role', 'alert');
          formActual.appendChild(aviso);
        }
        aviso.textContent = 'No se confirmó el registro. Puedes reenviar las mismas respuestas sin crear otro intento. No cierres esta página si deseas reintentar.';
      });
  }
  var historial = document.getElementById('quiz-historial');
  var historialLista = document.getElementById('quiz-historial-lista');
  var historialEstado = document.getElementById('quiz-historial-estado');
  var historialMas = document.getElementById('quiz-historial-mas');
  var cursorHistorial = null;
  var peticionHistorial = 0;
  function limpiarHistorial() {
    peticionHistorial++;
    cursorHistorial = null;
    if (historialLista) historialLista.replaceChildren();
    if (historialMas) historialMas.hidden = true;
    if (historialEstado) historialEstado.textContent = '';
  }
  function cargarHistorial(mas) {
    if (!historial || !historial.open) return;
    if (!mas) limpiarHistorial();
    if (mas && cursorHistorial === null) return;
    var token = typeof tokenEstudiante === 'function' ? tokenEstudiante() : '';
    if (!token) {
      historialEstado.textContent = 'Inicia sesión para consultar tus evaluaciones.';
      return;
    }
    var solicitud = ++peticionHistorial;
    historialMas.hidden = true;
    historialEstado.textContent = 'Consultando historial…';
    var ruta = '/api/usuarios/me/intentos' + (mas ? '?antes_de=' + encodeURIComponent(cursorHistorial) : '');
    api(ruta, { headers: cabecerasSesion(), cache: 'no-store' }).then(function(data) {
      if (solicitud !== peticionHistorial || token !== tokenEstudiante()) return;
      if (!Array.isArray(data.intentos)) throw new Error('Historial inválido');
      data.intentos.forEach(function(i) {
        var fila = document.createElement('article');
        fila.className = 'quiz-card-student';
        var titulo = document.createElement('h3');
        titulo.textContent = i.titulo;
        var resultado = document.createElement('p');
        resultado.textContent = 'Intento ' + i.numero + ' · ' + i.porcentaje + '% · ' + i.correctas + ' de ' + i.total + ' correctas';
        var fecha = document.createElement('small');
        fecha.textContent = i.enviado_en;
        fila.append(titulo, resultado, fecha);
        historialLista.appendChild(fila);
      });
      cursorHistorial = data.siguiente == null ? null : data.siguiente;
      historialMas.hidden = cursorHistorial === null;
      historialEstado.textContent = historialLista.children.length ? historialLista.children.length + ' intentos mostrados' : 'Todavía no tienes evaluaciones registradas.';
    }).catch(function() {
      if (solicitud !== peticionHistorial || token !== tokenEstudiante()) return;
      historialEstado.textContent = 'No se pudo consultar el historial. Comprueba tu sesión y conexión al nodo.';
      historialMas.hidden = cursorHistorial === null;
    });
  }
  if (historial) {
    historial.addEventListener('toggle', function() {
      if (historial.open) cargarHistorial(false);
      else limpiarHistorial();
    });
    historialMas.onclick = function() { cargarHistorial(true); };
    document.getElementById('quiz-historial-recargar').onclick = function() { cargarHistorial(false); };
  }

  var inicioEstado = document.getElementById('mi-aprendizaje-estado');
  var inicioUltimo = document.getElementById('mi-aprendizaje-ultimo');
  var inicioEntrar = document.getElementById('mi-aprendizaje-entrar');
  var inicioHistorial = document.getElementById('mi-aprendizaje-historial');
  var inicioSolicitud = 0;
  var recomendaciones = document.getElementById('mi-aprendizaje-recomendaciones');
  var sugerencias = document.getElementById('mi-aprendizaje-sugerencias');
  function mostrarSugerencias(intentos, solicitud, token) {
    if (!recomendaciones || !sugerencias) return;
    var recientes = new Map();
    intentos.forEach(function(i) {
      if (!recientes.has(i.quiz_id)) recientes.set(i.quiz_id, i);
    });
    var candidatos = Array.from(recientes.values()).filter(function(i) {
      return typeof i.porcentaje === 'number' && i.porcentaje < 70;
    }).sort(function(a, b) { return a.porcentaje - b.porcentaje; });
    api('/api/quizzes', { cache: 'no-store' }).then(function(disponibles) {
      if (solicitud !== inicioSolicitud || token !== tokenEstudiante()) return;
      if (!Array.isArray(disponibles)) return;
      var ids = new Set(disponibles.map(function(q) { return q.id; }));
      candidatos.filter(function(i) { return ids.has(i.quiz_id); }).slice(0, 3).forEach(function(i) {
        var fila = document.createElement('article');
        var titulo = document.createElement('h4');
        titulo.textContent = i.titulo;
        var razon = document.createElement('p');
        razon.textContent = 'Tu último intento obtuvo ' + i.porcentaje + '%. Puedes repasar este tema antes de volver a practicar.';
        var boton = document.createElement('button');
        boton.type = 'button';
        boton.className = 'quiz-secondary';
        boton.textContent = 'Consultar actividad';
        boton.onclick = function() {
          if (token !== tokenEstudiante()) return;
          setView('cuestionarios');
          cargar(i.quiz_id);
        };
        fila.append(titulo, razon, boton);
        sugerencias.appendChild(fila);
      });
      if (!sugerencias.children.length) {
        sugerencias.textContent = 'Explora nuevas actividades o repasa los temas que quieras reforzar.';
      }
      recomendaciones.hidden = false;
    }).catch(function() { /* sin catálogo confirmado no se ofrecen enlaces */ });
  }
  function actualizarInicio() {
    if (!inicioEstado) return;
    var solicitud = ++inicioSolicitud;
    inicioUltimo.hidden = true;
    if (recomendaciones) recomendaciones.hidden = true;
    if (sugerencias) sugerencias.replaceChildren();
    ['titulo', 'resultado', 'fecha'].forEach(function(campo) {
      document.getElementById('mi-aprendizaje-' + campo).textContent = '';
    });
    var token = typeof tokenEstudiante === 'function' ? tokenEstudiante() : '';
    inicioEntrar.hidden = !!token;
    inicioHistorial.hidden = !token;
    if (!token) {
      inicioEstado.textContent = 'Entra con tu cuenta para consultar tu actividad académica.';
      return;
    }
    inicioEstado.textContent = 'Consultando tu última evaluación…';
    api('/api/usuarios/me/intentos', { headers: cabecerasSesion(), cache: 'no-store' }).then(function(data) {
      if (solicitud !== inicioSolicitud || token !== tokenEstudiante()) return;
      if (!Array.isArray(data.intentos)) throw new Error('Historial inválido');
      mostrarSugerencias(data.intentos, solicitud, token);
      var ultimo = data.intentos[0];
      if (!ultimo) {
        inicioEstado.textContent = 'Todavía no tienes evaluaciones registradas. Explora los cuestionarios disponibles.';
        return;
      }
      inicioEstado.textContent = 'Última evaluación registrada';
      document.getElementById('mi-aprendizaje-titulo').textContent = ultimo.titulo;
      document.getElementById('mi-aprendizaje-resultado').textContent = ultimo.porcentaje + '% · ' + ultimo.correctas + ' de ' + ultimo.total + ' correctas';
      document.getElementById('mi-aprendizaje-fecha').textContent = ultimo.enviado_en;
      inicioUltimo.hidden = false;
    }).catch(function() {
      if (solicitud !== inicioSolicitud || token !== tokenEstudiante()) return;
      inicioEstado.textContent = 'No se pudo consultar tu actividad. Puedes seguir explorando los recursos.';
    });
  }
  if (inicioEntrar) inicioEntrar.onclick = function() { pedirLogin('Entra para consultar tu aprendizaje.'); };
  if (inicioHistorial) inicioHistorial.onclick = function() {
    setView('cuestionarios');
    mostrarCatalogo();
    if (historial) historial.open = true;
  };

  var sesionObservada = typeof tokenEstudiante === 'function' ? tokenEstudiante() : '';
  if (typeof onStateChange === 'function') {
    onStateChange(function () {
      var actual = typeof tokenEstudiante === 'function' ? tokenEstudiante() : '';
      if (actual !== sesionObservada) {
        sesionObservada = actual;
        actualizarInicio();
        limpiarHistorial();
        if (historial) historial.open = false;
        player.innerHTML = '';
        mostrarCatalogo();
      }
    });
  }
  actualizarInicio();
  mostrarCatalogo();
  if (location.hash === '#cuestionarios') setTimeout(function () { setView('cuestionarios'); }, 0);
  window.addEventListener('hashchange', function () { if (location.hash === '#cuestionarios') setView('cuestionarios'); });
})();
