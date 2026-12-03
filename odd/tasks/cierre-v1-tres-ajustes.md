# Cierre de la primera versión — tres ajustes del módulo

**Origen:** segunda auditoría, comunicada por el integrante y confirmada por el humano. Rama `feat/dev2-profesor-alumno`.
**Alcance:** los tres ajustes concretos listados en S1–S3. No se rediseña lo existente ni se agregan funcionalidades (S4).

---

## Specs

**S1.** «Cuando el administrador crea un docente, la contraseña inicial no queda marcada como temporal. El aviso funciona cuando se restablece la contraseña, pero no al crear la cuenta.»

**S2.** «La API de participantes y resultados funciona correctamente, pero falta la interfaz para que el docente pueda consultar esos resultados desde su panel.»

**S3.** «Hay 54 pruebas HTTP comunes que no se ejecutan cuando compilamos con ZIM. El problema está en la inicialización de AppState::for_test. Necesitamos que las pruebas de identidad, permisos y evaluaciones se ejecuten tanto en Core como en Full.»

**S4.** «No hace falta rediseñar lo que ya tienes ni agregar más funcionalidades por ahora. Estamos cerrando esta primera versión educativa.»

---

## Tasks

| ID | Spec | Tarea | Ruta | Commit |
|---|---|---|---|---|
| — | — | Plan de los tres ajustes | — | `069956e` |
| T1 | S1 | Marcar como temporal la clave que pone un tercero al crear la cuenta: `crear_usuario_con_clave_de_tercero` en `src/db.rs`, usado por `admin_crear_docente` y `profesor_crear_estudiante`; el auto-registro sigue con `crear_usuario`. Dos tests RED/GREEN (db y HTTP) | inline | `537e663` |
| T2 | S2 | Pestaña «Resultados» en `static/profesor.html`: selector de cuestionario + tabla de participantes, reutilizando `peticionPanel`, `mostrarLoading/Error/Contenido` y `renderProgressBar` | inline | `02d2b64` |
| T3 | S3 | `for_test` e `ip_de_prueba` pasan a `#[cfg(test)]`; los seis módulos con las 54 pruebas pierden el `not(feature = "zim")`; `ZimLibrary::vacia()` bajo `cfg(test)` alimenta el campo `zim` en Full. `http_degradacion` (3 pruebas del 503 sin ZIM) sigue gated | inline | `72224e6` |

---

## Log

**L1** (pedido del humano, verbatim):

> Ok. Me han comunicado esto y lo confirmo:
> Primo, ya terminó la segunda auditoría. Las correcciones de seguridad que hiciste funcionan correctamente y las tres comprobaciones de GitHub Actions están en verde.
>
> Quedan tres ajustes concretos de tu módulo:
>
> 1. Cuando el administrador crea un docente, la contraseña inicial no queda marcada como temporal. El aviso funciona cuando se restablece la contraseña, pero no al crear la cuenta.
>
> 2. La API de participantes y resultados funciona correctamente, pero falta la interfaz para que el docente pueda consultar esos resultados desde su panel.
>
> 3. Hay 54 pruebas HTTP comunes que no se ejecutan cuando compilamos con ZIM. El problema está en la inicialización de AppState::for_test. Necesitamos que las pruebas de identidad, permisos y evaluaciones se ejecuten tanto en Core como en Full.
>
> Por mi parte voy a encargarme de consolidar la identidad de las sesiones, la revocación del administrador y las migraciones.
>
> No hace falta rediseñar lo que ya tienes ni agregar más funcionalidades por ahora. Estamos cerrando esta primera versión educativa.
>
> Además, el integrante adelantó e hizo lo siguiente:
> Adelanté las verificaciones de SQLite y dejé la evidencia reproducible en el commit local 6c95dfe.
>
> - Migraciones. Comprobé la integridad y las claves foráneas de los esquemas históricos de 2858404, a7004f3 y 3ad83a8. Confirmé que 006_usuarios.sql tiene dos checksums históricos que D-04b debe contemplar, y que recrear una cuenta con el mismo nombre asigna otro ID.
> - Restauración. Confirmé con una copia SQLite en WAL que restaurar una versión anterior y conservar el secreto reproduce la firma de prueba revocada. Rotar el secreto mantiene esa firma inválida. Este control usa HMAC aislado. Sigue pendiente la prueba con JWT y el servidor.
> - Autorización. Identifiqué que las rutas de progreso se montan fuera de las capas de sesión y que la edición del perfil comparte capa con el cambio de clave. Dejé ambos casos registrados para cerrar la restricción de credenciales temporales.
>
> Comprobación reproducible · Evidencia y matriz Core/Full · Diff acumulado
>
> La reserva sigue pendiente de respuesta. Los archivos compartidos y la rama de Neir siguen intactos. Quedan pendientes las correcciones, las migraciones y las pruebas Core/Full y de navegador. Reserva en el PR #20
>
> La rama neir es esta

**L2** (decisión del humano sobre el alcance de S1, verbatim de la opción elegida): «Todo password puesto por un tercero (recomendado)». Regla única: auto-registro sin marca; admin→docente y docente→alumno con marca. Consecuencia asumida: `POST /api/profesor/usuarios` empieza a devolver el alumno con `credencial_emergencia = 1` y ese alumno verá el aviso en su primer login.

**L3** (evidencia del mapeo). El discriminador `creado_por.is_some()` **no sirve**: el admin del dispositivo no tiene fila en `usuarios` y llega como `None` (`src/main.rs:1994`), igual que el auto-registro. Por eso la distinción la lleva la ruta, que es la única que sabe quién eligió la clave. Ninguna de las 54 pruebas toca `/zim`, así que perder el gate no cambia sus expectativas. `libzim`/`xapian` no están instalados en esta máquina: Full no se puede compilar localmente, la verificación de T3 corresponde al job `con-zim` del CI.

**L4** (verificación observada).

- T1: RED en las dos capas (db y HTTP) antes del cambio, GREEN después.
- Core completo: 157 (bins) + 78 (lib) + 11 (arranque) + 3 (integración), 0 fallos, exit 0 con `pipefail`; repetido para bins tras los cambios de T3: 157 en verde.
- `cargo clippy --all-targets -- -D warnings` limpio y `cargo fmt --check` sin salida, con las tres unidades aplicadas.
- Comprobación funcional contra el binario (14/14): alta del admin → el primer login avisa `debe_cambiar_password`; al elegir clave propia se apaga; quiz publicado; entrega de un alumno; `GET participantes` devuelve `total=1` con nombre, usuario, intentos y mejor porcentaje; `/profesor/` sirve las seis piezas de la pestaña.
- **Pendiente**: la corrida `con-zim` del CI (Full) y la prueba de navegador de la pestaña; ninguna de las dos se puede ejecutar en este equipo.
