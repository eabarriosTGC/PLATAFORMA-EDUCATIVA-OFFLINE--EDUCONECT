# DEV6-004 — búsqueda indexada

El motor actual usa zim-rs 0.1.1 (rango Cargo). No se ha confirmado que exponga Searcher o SuggestionSearcher de libzim. No confundir con zimfile, zimru o libzim-rs. CI inspecciona el código de la dependencia efectivamente resuelta y conserva Cargo.lock para revisión.

## Contrato propuesto (no implementado)
GET /api/library/{name}/search?q=...&limit=20&mode=title
- q recortada, 2–128 caracteres; limit 1–30; mode title o fulltext.
- Respuesta: mode, results (title, path), sin HTML ni rutas del sistema.
- 400 parámetros inválidos, 404 biblioteca inexistente, 422 archivo inválido, 503 saturación, 501 modo no soportado. No devolver lista vacía si falta índice.
- Reutilizar presupuesto de dos operaciones y lectores existentes; no recorrer todos los artículos ni crear un índice duplicado en RAM.
- Verificar títulos Unicode, prefijos, cero coincidencias, límites, ausencia de índice fulltext, saturación y enlaces de resultados. Fixture D05b solo tiene índice de títulos.

## Alternativas
1. Usar API nativa expuesta por la dependencia si existe.
2. Si falta, evaluar puente mínimo a libzim SuggestionSearcher/Searcher, con revisión de ABI, licencias, errores C++ y Windows; no introducirlo sin prueba.
3. Comparar Kiwix Serve como referencia. No sustituir lector actual sin validación.

No hay resultados de rendimiento ni búsqueda funcional en esta entrega.
