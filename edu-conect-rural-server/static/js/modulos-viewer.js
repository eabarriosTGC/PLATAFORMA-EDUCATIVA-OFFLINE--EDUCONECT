/* js/modulos-viewer.js — Visor de Módulos Interactivos Educativos */
(function() {
  var grid, empty, loading, viewerModal, buscar, materia, estado, reintentar;
  var catalogo = null, cargando = false, escHandler = null, focoAnterior = null;

  function init() {
    grid = document.getElementById('modulos-grid');
    empty = document.getElementById('modulos-empty');
    loading = document.getElementById('modulos-loading');

    buscar = document.getElementById('modulos-buscar');
    materia = document.getElementById('modulos-materia');
    estado = document.getElementById('modulos-estado');
    reintentar = document.getElementById('modulos-reintentar');
    if (buscar) buscar.addEventListener('input', aplicarFiltros);
    if (materia) materia.addEventListener('change', aplicarFiltros);
    if (reintentar) reintentar.addEventListener('click', loadModulos);

    // Cargar cuando se active la vista
    onStateChange(function(state) {
      if (state.activeView === 'modulos') {
        loadModulos();
      }
    });

    // Cargar inmediatamente si ya estamos en modulos
    if (AppState.activeView === 'modulos') {
      loadModulos();
    }
  }

  function loadModulos() {
    if (!grid || cargando || catalogo !== null) return;
    cargando = true;
    showLoading();
    if (reintentar) reintentar.hidden = true;
    if (estado) estado.textContent = 'Cargando módulos…';
    fetch('/api/modulos')
      .then(function(r) {
        if (!r.ok) throw new Error('Catálogo no disponible');
        return r.json();
      })
      .then(function(data) {
        if (!data || !Array.isArray(data.modulos)) throw new Error('Catálogo inválido');
        catalogo = data.modulos;
        cargando = false;
        hideLoading();
        if (materia) {
          var categorias = Array.from(new Set(catalogo.map(function(m) { return m.categoria; }).filter(Boolean))).sort();
          categorias.forEach(function(c) {
            var opcion = document.createElement('option');
            opcion.value = c;
            opcion.textContent = c;
            materia.appendChild(opcion);
          });
        }
        aplicarFiltros();
        renderRutas();
      })
      .catch(function() {
        catalogo = null;
        cargando = false;
        hideLoading();
        if (estado) estado.textContent = 'No se pudo cargar el catálogo. Comprueba la conexión al servidor local.';
        if (reintentar) reintentar.hidden = false;
      });
  }

  function normalizar(valor) {
    return String(valor || '').normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLowerCase().trim();
  }

  function aplicarFiltros() {
    if (catalogo === null) return;
    var consulta = normalizar(buscar && buscar.value);
    var categoria = materia && materia.value;
    var visibles = catalogo.filter(function(m) {
      return (!categoria || m.categoria === categoria) &&
        normalizar([m.titulo, m.descripcion, m.categoria].join(' ')).includes(consulta);
    });
    renderGrid(visibles);
    if (empty) {
      empty.textContent = catalogo.length ? 'No hay módulos que coincidan con los filtros.' : 'No hay módulos instalados.';
      empty.style.display = visibles.length ? 'none' : 'block';
    }
    if (estado) estado.textContent = visibles.length + ' de ' + catalogo.length + ' módulos';
  }

  function renderRutas() {
    var destino = document.getElementById('rutas-aprendizaje-lista');
    if (!destino || !catalogo) return;
    destino.replaceChildren();
    var rutas = [
      { titulo: 'Matemáticas en el entorno cotidiano', pasos: ['mate-201', 'mate-202', 'mate-203', 'mate-204'] },
      { titulo: 'Explorando el entorno de La Guajira', pasos: ['cien-301', 'cien-302', 'cien-303'] }
    ];
    rutas.forEach(function(ruta) {
      var seccion = document.createElement('section');
      var titulo = document.createElement('h3');
      titulo.textContent = ruta.titulo;
      seccion.appendChild(titulo);
      var lista = document.createElement('ol');
      ruta.pasos.forEach(function(id) {
        var mod = catalogo.find(function(m) { return m.id === id; });
        var paso = document.createElement('li');
        var boton = document.createElement('button');
        boton.type = 'button';
        boton.className = 'quiz-secondary';
        boton.style.cssText = 'min-height:44px;white-space:normal;text-align:left;margin:4px 0;';
        boton.textContent = mod ? mod.titulo : 'Recurso no instalado (' + id + ')';
        boton.disabled = !mod;
        if (mod) boton.onclick = function() { abrirModulo(mod); };
        paso.appendChild(boton);
        lista.appendChild(paso);
      });
      seccion.appendChild(lista);
      destino.appendChild(seccion);
    });
  }

  function renderGrid(modulos) {
    grid.innerHTML = '';
    modulos.forEach(function(mod) {
      var card = createCard(mod);
      grid.appendChild(card);
    });
  }

  function createCard(mod) {
    var card = document.createElement('div');
    card.className = 'modulo-card';
    card.tabIndex = 0;
    card.setAttribute('role', 'button');
    card.addEventListener('keydown', function(e) {
      if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); abrirModulo(mod); }
    });
    card.style.cssText = 'background:var(--card, #fff);border-radius:16px;padding:20px;cursor:pointer;transition:transform 0.2s,box-shadow 0.2s;display:flex;flex-direction:column;gap:8px;border:1px solid var(--border);';
    card.onmouseenter = function() { this.style.transform='translateY(-4px)'; this.style.boxShadow='0 8px 25px rgba(0,0,0,0.15)'; };
    card.onmouseleave = function() { this.style.transform=''; this.style.boxShadow=''; };

    var etiquetaClass = mod.etiqueta === 'PhET' ? 'etiqueta-phet' : 'etiqueta-dba';
    var etiquetaColor = mod.etiqueta === 'PhET' ? '#4ECDC4' : '#FF6B6B';

    card.innerHTML = 
      '<div style="font-size:2.5rem;text-align:center;">' + escHtml(mod.icono) + '</div>' +
      '<h3 style="font-size:1rem;color:var(--text);margin:0;">' + escHtml(mod.titulo) + '</h3>' +
      '<div style="font-size:0.75rem;color:var(--text-muted);">' + escHtml(mod.categoria) + '</div>' +
      '<div style="margin-top:auto;display:flex;justify-content:space-between;align-items:center;">' +
        '<span style="font-size:0.7rem;padding:2px 8px;border-radius:8px;background:' + etiquetaColor + ';color:#fff;">' + escHtml(mod.etiqueta) + '</span>' +
        '<span style="font-size:0.8rem;color:var(--accent);">Abrir →</span>' +
      '</div>';

    card.addEventListener('click', function() {
      abrirModulo(mod);
    });

    return card;
  }

  function abrirModulo(mod) {
    // Crear modal con iframe
    removeViewer();

    focoAnterior = document.activeElement;
    var overlay = document.createElement('div');
    overlay.setAttribute('role', 'dialog');
    overlay.setAttribute('aria-label', mod.titulo || 'Módulo educativo');
    overlay.className = 'modulo-overlay';
    overlay.style.cssText = 'position:fixed;top:0;left:0;right:0;bottom:0;background:rgba(0,0,0,0.85);z-index:1000;display:flex;flex-direction:column;';

    var toolbar = document.createElement('div');
    toolbar.style.cssText = 'display:flex;align-items:center;gap:12px;padding:10px 16px;background:var(--card, #fff);border-bottom:1px solid var(--border);';
    toolbar.innerHTML = 
      '<button class="modulo-close" style="background:var(--accent);border:none;color:#fff;padding:6px 14px;border-radius:8px;cursor:pointer;font-size:0.9rem;">✕ Cerrar</button>' +
      '<span style="color:var(--text);font-weight:600;flex:1;">' + escHtml(mod.titulo) + '</span>' +
      '<span style="color:var(--text-muted);font-size:0.8rem;">' + escHtml(mod.categoria) + '</span>' +
      '<a href="' + escAttr(mod.path) + '" target="_blank" rel="noopener noreferrer" style="color:var(--accent);text-decoration:none;font-size:0.8rem;">🔗 Abrir en pestaña</a>';

    var iframe = document.createElement('iframe');
    iframe.src = mod.path;
    iframe.title = mod.titulo || 'Módulo educativo';
    iframe.style.cssText = 'flex:1;width:100%;border:none;background:#fff;';

    overlay.appendChild(toolbar);
    overlay.appendChild(iframe);
    document.body.appendChild(overlay);

    overlay.querySelector('.modulo-close').addEventListener('click', function() {
      removeViewer();
    });

    // Esc para cerrar
    escHandler = function(e) {
      if (e.key === 'Escape') removeViewer();
    };
    document.addEventListener('keydown', escHandler);

    viewerModal = overlay;
    overlay.querySelector('.modulo-close').focus();
  }

  function removeViewer() {
    if (viewerModal) {
      viewerModal.remove();
      viewerModal = null;
      if (escHandler) document.removeEventListener('keydown', escHandler);
      escHandler = null;
      if (focoAnterior && focoAnterior.isConnected) focoAnterior.focus();
      focoAnterior = null;
    }
  }

  function showLoading() {
    if (loading) loading.style.display = 'block';
    if (empty) empty.style.display = 'none';
  }

  function hideLoading() {
    if (loading) loading.style.display = 'none';
  }

  function escHtml(str) {
    if (!str) return '';
    var div = document.createElement('div');
    div.textContent = str;
    return div.innerHTML;
  }

  function escAttr(str) {
    if (!str) return '';
    return str.replace(/&/g,'&amp;').replace(/"/g,'&quot;').replace(/'/g,'&#39;');
  }

  window.modulosViewerInit = init;
  window.abrirModulo = abrirModulo;
})();
