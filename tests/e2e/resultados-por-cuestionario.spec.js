// @ts-check
// T4 (S5): la pestaña «Resultados» del panel del profesor no debe mezclar los
// resultados de dos cuestionarios cuando el docente cambia de selección con una
// petición todavía en vuelo.
//
// El test no usa datos del servidor: el token de sesión es de mentira y las
// respuestas de `/api/profesor/quizzes` y de `.../participantes` se interceptan.
// Así el escenario es determinista: A tarda y B responde enseguida.
const { test, expect } = require('@playwright/test');

const BASE = process.env.E2E_BASE_URL || 'http://localhost:8080';

// Demora de la respuesta del cuestionario A. Tiene que ser bastante mayor que el
// tiempo que tarda el docente en elegir B, para que A llegue último.
const DEMORA_A_MS = 700;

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
 * Deja el panel del profesor abierto sin login real (token de mentira en
 * sessionStorage, respuestas interceptadas) y devuelve las señales del arnés
 * sobre la petición del cuestionario A.
 */
async function prepararPanel(page, { demoraA = 0, fallaA = false } = {}) {
  // Señales del arnés, no del panel: cuando la petición de A sale y cuando su
  // respuesta ya llegó al navegador.
  let avisarPeticionA = () => {};
  const peticionAEnCurso = new Promise((resolve) => { avisarPeticionA = resolve; });
  let avisarRespuestaA = () => {};
  const respuestaALlego = new Promise((resolve) => { avisarRespuestaA = resolve; });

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
        avisarPeticionA();
        if (demoraA > 0) await new Promise((resolve) => setTimeout(resolve, demoraA));
        if (fallaA) {
          await route.fulfill({ status: 500, contentType: 'text/plain', body: 'falló el cuestionario A' });
          avisarRespuestaA();
          return;
        }
        await route.fulfill({ contentType: 'application/json', body: JSON.stringify(PARTICIPANTES[1]) });
        avisarRespuestaA();
        return;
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
  return { peticionAEnCurso, respuestaALlego };
}

test.describe('Resultados por cuestionario', () => {
  test('cambiar rápido de cuestionario no mezcla los resultados', async ({ page }) => {
    const { peticionAEnCurso, respuestaALlego } = await prepararPanel(page, { demoraA: DEMORA_A_MS });

    // 1. Abrir la pestaña: se pide el primer cuestionario (A) y su respuesta tarda.
    await page.locator('#tab-btn-resultados').click();
    await peticionAEnCurso;
    await expect(page.locator('#resultados-quiz option')).toHaveCount(2);

    // 2. Elegir B ANTES de que llegue A: B responde enseguida.
    await page.locator('#resultados-quiz').selectOption('2');
    await expect(page.locator('#resultados-table')).toContainText('ALUMNO-DE-B');

    // 3. Cuando por fin llega la respuesta vieja de A, la tabla debe seguir
    //    mostrando B. Sin token de petición, A pisa a B acá.
    await respuestaALlego;
    await page.waitForTimeout(300); // el panel procesa la respuesta vieja

    await expect(page.locator('#resultados-table')).toContainText('ALUMNO-DE-B');
    await expect(page.locator('#resultados-table')).not.toContainText('ALUMNO-DE-A');
    await expect(page.locator('#resultados-quiz')).toHaveValue('2');
  });

  test('un error viejo no tapa los resultados del cuestionario elegido', async ({ page }) => {
    // El `.catch` tiene el mismo riesgo: sin token, el error de A pinta el aviso
    // sobre la selección actual y esconde la tabla de B.
    const { peticionAEnCurso, respuestaALlego } = await prepararPanel(page, { demoraA: DEMORA_A_MS, fallaA: true });

    await page.locator('#tab-btn-resultados').click();
    await peticionAEnCurso;
    await expect(page.locator('#resultados-quiz option')).toHaveCount(2);

    await page.locator('#resultados-quiz').selectOption('2');
    await expect(page.locator('#resultados-table')).toContainText('ALUMNO-DE-B');

    await respuestaALlego;
    await page.waitForTimeout(300); // el panel procesa el error viejo

    await expect(page.locator('#resultados-error')).toBeHidden();
    await expect(page.locator('#resultados-table')).toContainText('ALUMNO-DE-B');
  });

  test('sin carrera, la pestaña carga el primer cuestionario y cambia al segundo', async ({ page }) => {
    // Comportamiento anterior de la pestaña que el token de petición no puede
    // alterar: A se muestra al abrir la pestaña, B al elegirlo con la petición
    // anterior ya terminada.
    const { respuestaALlego } = await prepararPanel(page);

    await page.locator('#tab-btn-resultados').click();
    await respuestaALlego;
    await expect(page.locator('#resultados-table')).toContainText('ALUMNO-DE-A');
    await expect(page.locator('#resultados-meta')).toHaveText('1 participante');

    await page.locator('#resultados-quiz').selectOption('2');
    await expect(page.locator('#resultados-table')).toContainText('ALUMNO-DE-B');
    await expect(page.locator('#resultados-table')).not.toContainText('ALUMNO-DE-A');
  });
});
