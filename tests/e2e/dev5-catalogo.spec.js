const { test, expect } = require('@playwright/test');

const modulos = [
  { id: 'mate', titulo: 'Geometría', descripcion: 'Figuras', categoria: 'Matemáticas', icono: '📐', etiqueta: 'DBA', path: '/modulos/mate-204/' },
  { id: 'ciencia', titulo: 'El agua', descripcion: 'Ciclo natural', categoria: 'Ciencias', icono: '💧', etiqueta: 'DBA', path: '/modulos/cien-301/' },
];

async function abrirCatalogo(page) {
  await page.goto('/app/');
  await page.locator('[data-view="modulos"]').first().click();
}

test('DEV5: filtros combinados, tildes y ausencia de coincidencias', async ({ page }) => {
  await page.route('**/api/modulos', route => route.fulfill({ json: { modulos, total: modulos.length } }));
  await abrirCatalogo(page);
  const cards = page.locator('#modulos-grid .modulo-card');
  await expect(cards).toHaveCount(2);
  await page.locator('#modulos-buscar').fill('geometria');
  await expect(cards).toHaveCount(1);
  await expect(cards.first()).toContainText('Geometría');
  await page.locator('#modulos-materia').selectOption('Ciencias');
  await expect(cards).toHaveCount(0);
  await expect(page.locator('#modulos-empty')).toContainText('coincidan');
  await page.locator('#modulos-buscar').fill('');
  await expect(cards).toHaveCount(1);
  await expect(cards.first()).toContainText('El agua');
});

test('DEV5: error de conexión y recuperación explícita', async ({ page }) => {
  let falla = true;
  await page.route('**/api/modulos', route => falla
    ? route.fulfill({ status: 503, json: {} })
    : route.fulfill({ json: { modulos, total: modulos.length } }));
  await abrirCatalogo(page);
  await expect(page.locator('#modulos-estado')).toContainText('No se pudo cargar');
  falla = false;
  await page.locator('#modulos-reintentar').click();
  await expect(page.locator('#modulos-grid .modulo-card')).toHaveCount(2);
  await expect(page.locator('#modulos-reintentar')).toBeHidden();
});

test('DEV5: abrir por teclado y devolver el foco al cerrar', async ({ page }) => {
  await page.route('**/api/modulos', route => route.fulfill({ json: { modulos, total: modulos.length } }));
  await page.route('**/modulos/mate-204/', route => route.fulfill({ contentType: 'text/html', body: '<h1>Geometría</h1>' }));
  await abrirCatalogo(page);
  const card = page.locator('#modulos-grid .modulo-card').first();
  await card.focus();
  await card.press('Enter');
  const dialog = page.getByRole('dialog', { name: 'Geometría' });
  await expect(dialog).toBeVisible();
  await expect(dialog.locator('iframe')).toHaveAttribute('title', 'Geometría');
  await expect(dialog.locator('.modulo-close')).toBeFocused();
  await page.keyboard.press('Escape');
  await expect(dialog).toHaveCount(0);
  await expect(card).toBeFocused();
});
