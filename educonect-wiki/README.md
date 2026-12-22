# DEV6-001 — EduConect Wiki

Prototipo independiente. No lee artículos ni valida el formato ZIM todavía.
No accede a SQLite, JWT, cuentas ni datos académicos. No sustituye el lector existente.

## Ejecutar
Linux: crear directorio zim, colocar archivos .zim y ejecutar desde este directorio:
```sh
mkdir -p zim
WIKI_ZIM_DIR=./zim WIKI_LISTEN=127.0.0.1:8090 cargo run --release
```
Windows PowerShell: crear zim y configurar $env:WIKI_ZIM_DIR="./zim", $env:WIKI_LISTEN="127.0.0.1:8090", ejecutar cargo run --release.

GET /health: proceso activo, reader not_implemented.
GET /api/library: nombres y tamaños de archivos regulares .zim (no sigue enlaces simbólicos durante el inventario). No certifica integridad.
Biblioteca inaccesible: 503. Directorio inicial inválido: arranque rechazado.
Por defecto escucha únicamente loopback. Para pruebas LAN aisladas configurar WIKI_LISTEN=0.0.0.0:8090. No publicar en Internet.

## Evaluación
Ver benchmark.md. No hay mediciones de rendimiento todavía.

## DEV6-002 (primera entrega)
En Linux con libzim-dev, libxapian-dev, libicu-dev y pkg-config: `cargo run --release --features zim`.
GET `/api/library/{name}/metadata` abre un ZIM local y devuelve el número de artículos. Máximo dos aperturas simultáneas; exceso 503. Archivo inválido 422. El directorio debe ser administrado por un operador confiable y no modificarse concurrentemente (no es una defensa contra carreras de filesystem). No sirve HTML ni búsqueda. Windows con motor nativo aún no validado. El perfil sin motor permanece portable.
