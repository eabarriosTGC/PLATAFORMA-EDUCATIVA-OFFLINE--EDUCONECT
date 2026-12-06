#!/usr/bin/env bash
# Corre la suite de tests del servidor dentro de Linux (WSL2), no en Windows.
#
# Por qué existe: Windows 11 con Smart App Control en "enforcement" bloquea los
# binarios de test recién compilados (os error 4551, "una directiva de Control de
# aplicaciones bloqueó este archivo"). En Linux la suite entera pasa, y desde T13
# los cinco tests de rutas de `config::tests_raices` ya no dependen del separador:
# construyen las dos partes con `PathBuf::join` sobre raíces absolutas reales.
#
# Uso, desde Windows:
#   wsl -d Ubuntu -- bash edu-conect-rural-server/scripts/test-linux.sh
#   wsl -d Ubuntu -- bash edu-conect-rural-server/scripts/test-linux.sh http_intentos
#
# El target de compilación va al filesystem de Linux ($HOME/.cache), no a /mnt/e:
# compilar Rust sobre el puente con Windows es mucho más lento.
#
# Requisito de honestidad: corré esto con el árbol quieto. Si un worker está
# escribiendo archivos, el resultado mezcla estados y no prueba nada.
set -euo pipefail

REPO="${REPO:-/mnt/e/Proyectos/PLATAFORMA-EDUCATIVA-OFFLINE--EDUCONECT}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/.cache/educonect-target}"

cd "$REPO/edu-conect-rural-server"

if [ "$#" -gt 0 ]; then
    exec cargo test "$1"
fi

exec cargo test --no-fail-fast
