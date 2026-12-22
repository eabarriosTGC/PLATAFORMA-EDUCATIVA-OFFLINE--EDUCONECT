# DEV5 — Experiencia del estudiante

Base DEV2: 8cfc11e. Trabajo independiente de PI-018. Sin merge.

| Unidad | Alcance | Dependencia |
|---|---|---|
| 002 | Catálogo: auditar semillas y rutas, excluir entradas no navegables | Ninguna |
| 003 | Retomar lección, página y video | Identidad y progreso propios |
| 004 | Historial personal de intentos, sin respuestas privadas ajenas | PI-018 |
| 005 | Inicio personal con datos reales | 003, 004 |
| 006 | Búsqueda y filtros por materia y nivel verificado | 002 |
| 007 | Borradores y reenvío idempotente de cuestionarios | PI-018, privacidad PWA |
| 008 | Teclado, foco, contraste, móvil | Ninguna |
| 009 | Favoritos personales | PI-018 |
| 010 | Rutas de aprendizaje con recursos existentes | 002, 003 |
| 011 | Cuaderno privado | PI-018 |
| 012 | Recomendaciones explicables, sin inferir diagnósticos | 004, 010 |
| 013 | Contenidos contextualizados y bilingües | Última etapa; colaboración y revisión comunitaria wayuu |

## DEV5-002: corte inicial

La semilla 002_modulos.sql tiene 37 registros, 16 con ruta inexistente en el árbol versionado y 21 con index.html presente. Hay 55 módulos ordinarios con index.html (34 no referenciados por esa semilla). PhET se cuenta aparte. Esto no demuestra disponibilidad de assets ni funcionamiento pedagógico.

El catálogo dinámico /api/modulos no usa esa semilla. El primer cambio exige index.html, porque ServeDir sirve ese archivo al abrir la URL del directorio. Se añade control negativo de HTML auxiliar y directorio llamado index.html. CI pendiente.

Pendiente: reconciliar catálogo SQL y buscador sin borrar IDs, revisar instalaciones existentes, probar HTTP real y assets, distinguir recursos externos/no instalados. No asignar equivalencias por similitud de título. No cambiar semillas históricas antes de coordinar D-04b.

## Criterios transversales

Acceso público sin Internet cuando el nodo esté disponible; datos personales únicamente de la cuenta autenticada; no presentar borradores como intentos registrados; no cachear datos privados en dispositivos compartidos; no inventar grados ni traducciones. Pruebas Core/Full, navegador y negativos antes de integrar. No se crean traducciones nuevas ni se certifican las existentes sin revisión humana.
