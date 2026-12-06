// @ts-check
// T4/T7 (S5): la pestaña «Resultados» del panel del profesor no debe mezclar los
// resultados de dos cuestionarios cuando el docente cambia de selección con una
// petición todavía en vuelo.
//
// El test no usa datos del servidor: el token de sesión es de mentira y las
// respuestas de `/api/profesor/quizzes` y de `.../participantes` se interceptan.
//
// **El orden de la carrera lo decide el arnés, no el reloj** (T7, R3-001/R4-002):
// la respuesta del cuestionario A no sale hasta que el test la libera —después de
// haber elegido B— y el test sólo compara cuando el navegador terminó de leer el
// cuerpo de esa respuesta vieja. Con un retardo fijo y un `waitForTimeout`, un
// runner cargado puede seleccionar B cuando A ya se pintó (no hay carrera) o
// dejar que la respuesta vieja llegue después de la espera (nadie la mira): en
// los dos casos el test pasa **sin ejercitar la guarda**.
const { test, expect } = require('@playwright/test');

const BASE = process.env.E2E_BASE_URL || 'http://localhost:8080';

const RUTA_PARTICIPANTES_A = '/api/profesor/quizzes/1/participantes';
const RUTA_PARTICIPANTES_B = '/api/profesor/quizzes/2/participantes';

const CUESTIONARIOS = [
  { id: 1, titulo: 'Cuestionario A', tema: 'Ciencias', total_preguntas: 2, publicado: true },
  { id: 2, titulo: 'Cuestionario B', tema: 'Matemáticas', total_preguntas: 2, publicado: true },
];

const PARTICIPANTES = {
  1: {
    total: 1,
    participantes: [{
      nombre: 'ALUMNO-DE-A',
      usuario: 'alumno-a',
      grado: '5°',
      intentos: 1,
      mejor_porcentaje: 50,
      ultimo_enviado_en: '2026-12-01T10:00:00Z',
    }],
  },
  2: {
    total: 1,
    participantes: [{
      nombre: 'ALUMNO-DE-B',
      usuario: 'alumno-b',
      grado: '6°',
      intentos: 2,
      mejor_porcentaje: 100,
      ultimo_enviado_en: '2026-12-02T10:00:00Z',
    }],
  },
};

/**
 * Deja constancia en la página de **cuándo el navegador terminó de intentar leer
 * el cuerpo** de cada respuesta, se cumpla o falle la lectura. Es la última señal
 * observable antes de que el panel pinte, así que esperarla (más un salto de
 * task, sin tiempo) alcanza para mirar el DOM ya actualizado. Sin esta señal
 * habría que dormir «un ratito» a ojo.
 */
async function instrumentarLecturasDeCuerpo(page) {
  await page.addInitScript(() => {
    window.__e2e_lecturas = { total: 0, urls: [] };
    const anotar = (url) => {
      window.__e2e_lecturas.total += 1;
      window.__e2e_lecturas.urls.push(String(url));
    };
    ['text', 'json'].forEach((metodo) => {
      const original = Response.prototype[metodo];
      Response.prototype[metodo] = function (...args) {
        const promesa = original.apply(this, args);
        // Se anota cuando la lectura TERMINA, se cumpla o falle: una respuesta de
        // error (500 con text/plain) puede rechazar el parse de `json()` o hacer
        // que el panel corte por `!response.ok` sin leer el cuerpo. Si sólo se
        // anotara al cumplirse, la barrera de esas rutas esperaría hasta el
        // timeout y el test colgaría en vez de ejercitar la guarda del `catch`.
        promesa.then(
          () => anotar(this.url),
          () => anotar(this.url),
        );
        return promesa;
      };
    });
  });
}

/**
 * Espera a que el navegador haya leído el cuerpo de la respuesta cuya URL
 * contiene `trozo`. Los microtasks que pintan la tabla cuelgan de esa lectura y
 * se drenan completos antes del siguiente task: por eso el salto de task que
 * sigue deja el DOM ya actualizado, sin esperar ningún tiempo fijo.
 */
async function esperarCuerpoLeido(page, trozo) {
  await page.waitForFunction(
    (fragmento) => {
      const lecturas = window.__e2e_lecturas;
      return !!lecturas && lecturas.urls.some((url) => url.indexOf(fragmento) !== -1);
    },
    trozo,
    { polling: 'raf' },
  );
  await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 0)));
}

/**
 * Deja el panel del profesor abierto sin login real (token de mentira en
 * sessionStorage, respuestas interceptadas) y devuelve los mandos del arnés:
 *
 * - `peticionAEnCurso`: la petición de A ya salió del panel.
 * - `liberarA()`: suelta la compuerta que retiene la respuesta de A.
 * - `esperarRespuestaA()`: el navegador terminó de leerla (y ya la procesó).
 * - `esperarRespuestaB()`: idem para B.
 *
 * Con `retenerA: true` la respuesta de A queda en la compuerta hasta que el test
 * la libere: nada de retardos, el orden es explícito.
 */
async function prepararPanel(page, { retenerA = false, fallaA = false } = {}) {
  let avisarPeticionA = () => {};
  const peticionAEnCurso = new Promise((resolve) => { avisarPeticionA = resolve; });
  let abrirCompuertaA = () => {};
  const compuertaA = new Promise((resolve) => { abrirCompuertaA = resolve; });
  let aPedida = false;

  await instrumentarLecturasDeCuerpo(page);
  await page.addInitScript(() => {
    sessionStorage.setItem('educonect_profesor_token', 'token-de-prueba');
  });

  await page.route(/\/api\/profesor\//, async (route) => {
    const ruta = new URL(route.request().url()).pathname;

    if (ruta === '/api/profesor/quizzes') {
      return route.fulfill({
        contentType: 'application/json',
        body: JSON.stringify(CUESTIONARIOS),
      });
    }

    const participantes = ruta.match(/^\/api\/profesor\/quizzes\/([^/]+)\/participantes$/);
    if (participantes) {
      const id = decodeURIComponent(participantes[1]);
      if (id === '1') {
        if (!aPedida) {
          aPedida = true;
          avisarPeticionA();
        }
        // Compuerta del arnés: la respuesta de A no sale hasta que el test la
        // libere, es decir, hasta después de que el docente haya elegido B.
        if (retenerA) await compuertaA;
        if (fallaA) {
          return route.fulfill({ status: 500, contentType: 'text/plain', body: 'falló el cuestionario A' });
        }
        return route.fulfill({ contentType: 'application/json', body: JSON.stringify(PARTICIPANTES[1]) });
      }
      if (id === '2') {
        return route.fulfill({ contentType: 'application/json', body: JSON.stringify(PARTICIPANTES[2]) });
      }
      return route.fulfill({ status: 404, contentType: 'application/json', body: '{"error":"cuestionario inexistente"}' });
    }

    // Arranque del panel: estas rutas no forman parte de lo que se prueba, pero
    // el token de mentira recibiría un 401 real y el panel cerraría la sesión
    // antes de llegar a la pestaña Resultados.
    if (ruta === '/api/profesor/reporte') {
      return route.fulfill({
        contentType: 'application/json',
        body: JSON.stringify({ total_estudiantes: 0, promedio_general: 0, cursos_activos: 0, cursos_completados: 0 }),
      });
    }
    if (ruta === '/api/profesor/estudiantes' || ruta === '/api/profesor/usuarios') {
      return route.fulfill({ contentType: 'application/json', body: JSON.stringify({ estudiantes: [], total: 0 }) });
    }
    return route.fulfill({ status: 404, contentType: 'application/json', body: '{"error":"ruta no interceptada"}' });
  });

  await page.goto(`${BASE}/profesor/`);
  await expect(page.getByRole('heading', { name: '📊 Panel del Profesor' })).toBeVisible();
  return {
    peticionAEnCurso,
    liberarA: () => abrirCompuertaA(),
    esperarRespuestaA: () => esperarCuerpoLeido(page, RUTA_PARTICIPANTES_A),
    esperarRespuestaB: () => esperarCuerpoLeido(page, RUTA_PARTICIPANTES_B),
  };
}

test.describe('Resultados por cuestionario', () => {
  test('cambiar rápido de cuestionario no mezcla los resultados', async ({ page }) => {
    const arnes = await prepararPanel(page, { retenerA: true });

    // 1. Abrir la pestaña: sale la petición de A y la compuerta la retiene.
    await page.locator('#tab-btn-resultados').click();
    await arnes.peticionAEnCurso;
    await expect(page.locator('#resultados-quiz option')).toHaveCount(2);

    // 2. Con A todavía en vuelo, elegir B: B responde enseguida.
    await page.locator('#resultados-quiz').selectOption('2');
    await arnes.esperarRespuestaB();
    await expect(page.locator('#resultados-table')).toContainText('ALUMNO-DE-B');

    // 3. Recién ahora se libera la respuesta vieja de A. Cuando el navegador
    //    terminó de leerla, el panel ya la procesó: sin token de petición, A
    //    pisa a B antes de esta comparación.
    await arnes.liberarA();
    await arnes.esperarRespuestaA();

    await expect(page.locator('#resultados-table')).toContainText('ALUMNO-DE-B');
    await expect(page.locator('#resultados-table')).not.toContainText('ALUMNO-DE-A');
    await expect(page.locator('#resultados-quiz')).toHaveValue('2');
  });

  test('un error viejo no tapa los resultados del cuestionario elegido', async ({ page }) => {
    // El `.catch` tiene el mismo riesgo: sin token, el error de A pinta el aviso
    // sobre la selección actual y esconde la tabla de B.
    const arnes = await prepararPanel(page, { retenerA: true, fallaA: true });

    await page.locator('#tab-btn-resultados').click();
    await arnes.peticionAEnCurso;
    await expect(page.locator('#resultados-quiz option')).toHaveCount(2);

    await page.locator('#resultados-quiz').selectOption('2');
    await arnes.esperarRespuestaB();
    await expect(page.locator('#resultados-table')).toContainText('ALUMNO-DE-B');

    await arnes.liberarA();
    await arnes.esperarRespuestaA();

    await expect(page.locator('#resultados-error')).toBeHidden();
    await expect(page.locator('#resultados-table')).toContainText('ALUMNO-DE-B');
  });

  test('sin carrera, la pestaña carga el primer cuestionario y cambia al segundo', async ({ page }) => {
    // Comportamiento anterior de la pestaña que el token de petición no puede
    // alterar: A se muestra al abrir la pestaña, B al elegirlo con la petición
    // anterior ya terminada.
    const arnes = await prepararPanel(page);

    await page.locator('#tab-btn-resultados').click();
    await arnes.esperarRespuestaA();
    await expect(page.locator('#resultados-table')).toContainText('ALUMNO-DE-A');
    await expect(page.locator('#resultados-meta')).toHaveText('1 participante');

    await page.locator('#resultados-quiz').selectOption('2');
    await arnes.esperarRespuestaB();
    await expect(page.locator('#resultados-table')).toContainText('ALUMNO-DE-B');
    await expect(page.locator('#resultados-table')).not.toContainText('ALUMNO-DE-A');
  });
});
