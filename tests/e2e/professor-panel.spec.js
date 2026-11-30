const { test, expect } = require('@playwright/test');

test.describe('Panel del profesor', () => {
  test('pide iniciar sesion antes de usar la app', async ({ page }) => {
    // La identidad ya no se declara escribiendo un nombre: se entra con una cuenta
    // (S3/S14). Este test comprueba solo lo que sigue siendo cierto y barato: sin
    // sesion, la app pide entrar y el campo de contrasena es de tipo password.
    //
    // GAP DECLARADO: el flujo autenticado del alumno (registrarse, entrar y que el
    // modal se cierre) NO esta cubierto por e2e todavia. Escribirlo exige crear una
    // cuenta en el entorno de pruebas y no se pudo ejecutar aca: no hay Playwright
    // instalado en este checkout.
    await page.goto('/app/');
    await expect(page.locator('#student-profile-modal')).toHaveClass(/visible/);
    await expect(page.locator('#student-login-usuario')).toBeVisible();
    await expect(page.locator('#student-login-password')).toHaveAttribute('type', 'password');
  });

  test('muestra login y protege los datos docentes', async ({ page, request }) => {
    const response = await request.get('/api/profesor/reporte');
    expect(response.status()).toBe(401);

    await page.goto('/profesor/');
    await expect(page.getByRole('heading', { name: 'Acceso docente' })).toBeVisible();
    await expect(page.locator('#app')).toBeHidden();
    await expect(page.locator('#login-password')).toHaveAttribute('type', 'password');
  });

  test('permite entrar, consultar y cerrar sesión con credenciales configuradas', async ({ page }) => {
    const password = process.env.E2E_ADMIN_PASSWORD;
    test.skip(!password, 'Defina E2E_ADMIN_PASSWORD para validar el flujo autenticado');

    await page.goto('/profesor/');
    // El panel arranca en modo cuenta (docente). Este test usa la credencial del
    // administrador del dispositivo, asi que marca la casilla explicita: el panel
    // hace UNA sola peticion al endpoint elegido, nunca prueba los dos.
    await page.locator('#login-modo-admin').check();
    await page.locator('#login-password').fill(password);
    await page.getByRole('button', { name: 'Entrar al panel' }).click();

    await expect(page.getByRole('heading', { name: '📊 Panel del Profesor' })).toBeVisible();
    await expect(page.locator('#stats-grid .stat-card')).toHaveCount(4);

    const api = await page.evaluate(() => fetch('/api/profesor/reporte', {
      headers: { Authorization: `Bearer ${sessionStorage.getItem('educonect_profesor_token')}` }
    }).then(r => r.status));
    expect(api).toBe(200);

    await page.getByRole('button', { name: 'Cerrar sesión' }).click();
    await expect(page.getByRole('heading', { name: 'Acceso docente' })).toBeVisible();
    expect(await page.evaluate(() => sessionStorage.getItem('educonect_profesor_token'))).toBeNull();
  });
});
