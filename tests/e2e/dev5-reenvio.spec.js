const { test, expect } = require('@playwright/test');

test('DEV5-007: reenvío conserva cuerpo y clave después de perder respuesta', async ({ page }) => {
  const entregas = [];
  await page.route('**/api/quizzes', r => r.fulfill({ json: [{ id: 99, titulo: 'Práctica', tema: 'Ciencias', total_preguntas: 1 }] }));
  await page.route('**/api/quizzes/99/jugar', r => r.fulfill({ json: {
    id: 99, titulo: 'Práctica', descripcion: '', preguntas: [{ type: 'choice', text: 'Pregunta', options: ['A', 'B'] }]
  } }));
  await page.route('**/api/quizzes/99/responder', r => {
    entregas.push(r.request().postDataJSON());
    return entregas.length === 1 ? r.abort('failed') : r.fulfill({ json: {
      persistido: true, porcentaje: 100, correctas: 1, total: 1, detalle: []
    } });
  });
  await page.goto('/app/#cuestionarios');
  await page.evaluate(() => { window.tokenEstudiante = () => 'token-sintetico'; });
  await page.locator('[data-quiz="99"]').click();
  await page.locator('#quiz-form input[type="radio"]').first().check();
  await page.getByRole('button', { name: 'Calificar actividad' }).click();
  await expect(page.locator('#quiz-envio-pendiente')).toBeVisible();
  await expect(page.locator('#quiz-form input[type="radio"]').first()).toBeDisabled();
  await page.getByRole('button', { name: 'Reintentar el mismo envío' }).click();
  await expect(page.locator('.quiz-score')).toHaveText('100%');
  await expect(page.locator('#quiz-envio-pendiente')).toHaveCount(0);
  expect(entregas).toHaveLength(2);
  expect(entregas[1]).toEqual(entregas[0]);
});
