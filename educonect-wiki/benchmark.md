# Protocolo comparativo — 4 GB RAM / 30 estudiantes

Comparar lector integrado, Kiwix Serve y EduConect Wiki con motor implementado (DEV6-002/003/004).
DEV6-001 solo admite medición de salud e inventario; no comparar estos endpoints con lectura real.

## Entorno
Servidor físico o VM con 4 GiB RAM total, misma CPU, disco, SO, configuración swap y red LAN. Registrar versiones, SHA-256 del ZIM español, tamaño y configuración de cada servicio. Generador de carga en otro equipo. Sin Internet durante lectura. Mantener servidor educativo activo en las tres variantes y medir su impacto. Ejecutar una variante por vez.

## Carga
30 usuarios virtuales, 60 s calentamiento, 300 s medición, pausa 1–3 s entre solicitudes. Tres repeticiones por variante, orden alternado. Separar arranque frío de caché caliente. Usar corpus fijo de artículos con imágenes, enlaces y búsquedas; comprobar contenido esperado, no solo HTTP 200. Registrar fallos y timeouts. No vaciar caché del SO en equipos compartidos.

## Métricas
RSS/PSS de procesos, memoria total del nodo, swap, CPU, arranque, p50/p95/p99, throughput, errores, latencia de evaluación educativa concurrente. Registrar resultados crudos y versiones. Objetivos preliminares, no resultados: error <1%, p95 artículos <2 s, p95 búsqueda <3 s, sin OOM ni swap sostenido, degradación p95 educativa <20%. Ajustar tras línea base.

## Sonda inicial
python3 benchmark.py http://127.0.0.1:8090/api/library --users 30 --seconds 300
Esta sonda mide únicamente HTTP de inventario, no Wikipedia. Ejecutar calentamiento separado. Registrar RAM/CPU externamente. No equivale a 30 alumnos reales.

## Seguridad
Origen separado, sin proxy de artículos bajo el origen educativo, sin credenciales compartidas, biblioteca solo lectura. Verificar cookies, CORS, almacenamiento y enlaces con navegador real antes de integración. No declarar H3 cerrado por separación de puerto solamente.

## Sonda de artículos DEV6-002b
Ejecutar el servicio con `--features zim` y WIKI_ZIM_DIR apuntando a tests/fixtures/zim. Desde el generador de carga:

```sh
python3 benchmark.py http://127.0.0.1:8090/api/library/fixture_d05b.zim/article --mode fixture --users 30 --seconds 60
python3 benchmark.py http://127.0.0.1:8090/api/library/fixture_d05b.zim/article --mode fixture --users 30 --seconds 300
```

La sonda selecciona cuatro artículos reproducibles y valida sus marcadores. Distingue errores HTTP (incluido 503 por saturación) de errores de contenido/transporte. Las latencias corresponden solo a solicitudes exitosas. No mide imágenes, búsqueda, RAM ni CPU; no representa una Wikipedia completa. Conservar esta línea base antes de reutilizar lectores. No se han ejecutado mediciones todavía.

## Comparación de modos (experimental)
WIKI_READER_MODE=baseline (predeterminado) abre por solicitud; persistent conserva hasta dos archivos abiertos en dos slots exclusivos. Los slots ocupados no se desalojan. Reiniciar el servicio al cambiar modo o biblioteca; no modificar archivos montados durante la ejecución. El límite de slots no es un límite de bytes de memoria nativa. El límite de HTML de 2 MiB se aplica después de descomprimir.

En Linux con systemd, ejecutar cada variante bajo el mismo límite externo provisional de 768 MiB (MemoryMax=768M, MemorySwapMax=0) y registrar memory.current, memory.peak y memory.events del cgroup. Este presupuesto es una hipótesis para el servicio Wiki, no una medición ni un límite de todo el nodo. Un OOM cuenta como fallo. El nodo completo debe tener 4 GiB y Core activo. No usar el límite para afirmar que el servicio consume 768 MiB.
