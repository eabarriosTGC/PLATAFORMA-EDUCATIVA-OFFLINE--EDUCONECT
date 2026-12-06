#!/usr/bin/env bash
# arrancar-servidor.sh — Montaje reproducible de la suite e2e contra un servidor real (T6)
# EduConect Rural — Plataforma educativa offline
#
# Qué corrige. La suite de `tests/e2e` no podía correr en CI por tres razones que
# este script resuelve de una vez:
#
#   1. **`APP_ROOT` incompleto.** El servidor sirve `/modulos` y `/static` desde
#      `$APP_ROOT/modulos` y `$APP_ROOT/static` (src/main.rs:636,647) y el
#      frontend desde `$APP_ROOT/frontend`. En el repositorio esos tres árboles
#      NO viven juntos: `static/` está en `edu-conect-rural-server/` y
#      `modulos/` en `edu-conect-rural-dashboard/`. Con un `APP_ROOT` incompleto
#      `/app/` y `/profesor/` responden 200 (su HTML va embebido con
#      `include_str!`) pero sus `<script>` dan `ERR_ABORTED`, y los tests fallan
#      como si el producto estuviera roto. Acá se arma ese layout plano con
#      enlaces simbólicos en el directorio de trabajo (en la imagen Docker ya
#      existe: `/app`).
#   2. **Secretos.** `JWT_SECRET` exige 32 caracteres y `ADMIN_INITIAL_PASSWORD`
#      mínimo 12 (src/config.rs): se generan efímeros por corrida con
#      `openssl rand`, nunca versionados. Un secreto corto no se «arregla»
#      aflojando la validación del producto, se envía configuración válida.
#   3. **`sleep` fijo.** No se espera un rato: se sondea `/health` con un plazo
#      acotado y se corta antes si el proceso muere, con el log a la vista.
#   4. **`env.sh` a medio escapar.** La contraseña que pasa el llamante se
#      escribe en `env.sh` con comillas simples correctas (`'` → `'\''`), así
#      que una clave válida con apóstrofos ni rompe el `source` del paso
#      siguiente ni ejecuta fragmentos (T7, R3-003/R4-001).
#   5. **`trap` sin techo.** Si este script falla después de arrancar, el
#      apagado es SIGTERM y, si el servidor no muere en un plazo corto, SIGKILL:
#      el script termina siempre y un servidor que ignora SIGTERM no lo cuelga
#      (T7, R3-002).
#
# No inventa un puerto fijo: un 8080 ocupado por otro servicio respondería
# `/health` 200 y daría un falso verde, así que el puerto se elige libre. Para
# eso se ignora un `LISTEN_ADDR` ajeno salvo que el llamante lo pida.
#
# Qué NO hace: no compila el binario, no instala Playwright, no ejecuta los
# specs y no mata el servidor al salir con éxito (el llamante es dueño de ese
# ciclo: `server.pid` está para eso). Sólo lo mata si este script falla después
# de arrancarlo.
#
# Uso:
#   tests/e2e/arrancar-servidor.sh <ruta-al-binario> <directorio-de-trabajo>
#
# Ejemplo:
#   bash tests/e2e/arrancar-servidor.sh \
#     edu-conect-rural-server/target/release/edu-conect-rural-server "$RUNNER_TEMP/e2e"
#   source "$RUNNER_TEMP/e2e/env.sh"
#   npx playwright test network.spec.js          # desde tests/e2e
#
# Variables de entorno:
#   JWT_SECRET              si viene definida, se respeta. Si no, se genera.
#   ADMIN_INITIAL_PASSWORD  idem; queda también como E2E_ADMIN_PASSWORD.
#   LISTEN_ADDR             dirección de escucha IPv4 (por defecto 127.0.0.1:<libre>).
#   E2E_PLAZO               plazo en segundos para /health (por defecto 180: el
#                           binario en debug tarda ~20 s, en release menos).
#   E2E_APAGADO_PLAZO       segundos que se le dan al SIGTERM antes de mandar
#                           SIGKILL al apagar por fallo (por defecto 5).
#
# Archivos que deja en <directorio-de-trabajo>:
#   approot/{static,modulos,frontend}   layout que el servidor espera
#   data/                               DATA_DIR nuevo y vacío
#   server.pid  server.log  env.sh
#
# Códigos de salida:
#   0  el servidor escucha y env.sh está listo (nada se mató)
#   1  falló: no llegó a /health dentro del plazo, murió, o el layout montado no
#      sirve; en stderr van el estado del proceso y el tail del log
#   2  NO VERIFICABLE — falta el binario, falta openssl/curl, falta un
#      directorio fuente o el directorio de trabajo no sirve para un DATA_DIR
#      nuevo (no medir nunca se lee como aprobación)

set -euo pipefail

BINARIO="${1:-}"
TRABAJO="${2:-}"
PLAZO="${E2E_PLAZO:-180}"
APAGADO_PLAZO="${E2E_APAGADO_PLAZO:-5}"

# ── La raíz del repositorio se deriva del script, nunca del CWD ─────
DIR_SCRIPT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
RAIZ_REPO="$(cd -- "$DIR_SCRIPT/../.." && pwd)"
FUENTE_STATIC="$RAIZ_REPO/edu-conect-rural-server/static"
FUENTE_MODULOS="$RAIZ_REPO/edu-conect-rural-dashboard/modulos"
FUENTE_FRONTEND="$RAIZ_REPO/edu-conect-rural-dashboard/out"

no_verificable() {
    echo "ERROR: $1" >&2
    echo "RESULTADO: NO VERIFICABLE — no se midió el arranque del servidor." >&2
    exit 2
}

PID_SERVIDOR=""

# `kill -0` responde 0 también para un hijo ya terminado y sin recolectar
# (zombi, estado Z): para este script ya murió. Sin `ps` disponible se asume
# vivo, que sólo cuesta el plazo y termina igual en SIGKILL.
sigue_vivo() {
    local pid="$1" estado
    kill -0 "$pid" 2>/dev/null || return 1
    estado="$(ps -o stat= -p "$pid" 2>/dev/null | tr -d '[:space:]' || true)"
    [[ "$estado" != Z* ]]
}

# Espeja el apagado acotado del workflow: SIGTERM, plazo corto y SIGKILL. Un
# `wait` sin techo detrás de un SIGTERM que el servidor ignora cuelga el script
# —y con él el paso de limpieza del workflow, que nunca llegaría a correr—.
# Después de SIGKILL el `wait` sólo recolecta: no se puede colgar.
apagar_servidor() {
    local pid="$1" limite
    if sigue_vivo "$pid"; then
        kill -TERM "$pid" 2>/dev/null || true
        limite=$((SECONDS + APAGADO_PLAZO))
        while (( SECONDS < limite )); do
            sigue_vivo "$pid" || break
            sleep 0.2
        done
        if sigue_vivo "$pid"; then
            echo "── El servidor (pid $pid) no terminó con SIGTERM en ${APAGADO_PLAZO}s: SIGKILL ──" >&2
            kill -KILL "$pid" 2>/dev/null || true
        fi
    fi
    wait "$pid" 2>/dev/null || true
    return 0
}

# Si el script falla DESPUÉS de arrancar, el servidor no queda huérfano.
# Con éxito no se toca: el llamante lo apaga por `server.pid`.
limpiar() {
    local codigo=$?
    if (( codigo != 0 )) && [[ -n "$PID_SERVIDOR" ]]; then
        echo "── Apagando el servidor arrancado por este script (pid $PID_SERVIDOR) ──" >&2
        apagar_servidor "$PID_SERVIDOR"
    fi
}
trap limpiar EXIT

# ── Precondiciones: no se mide nada si falta un insumo ─────────────
[[ -n "$BINARIO" && -n "$TRABAJO" ]] \
    || no_verificable "faltan argumentos. Uso: $0 <ruta-al-binario> <directorio-de-trabajo>"
[[ -e "$BINARIO" ]] \
    || no_verificable "no existe el binario «$BINARIO». Compilalo antes: cargo build --release"
[[ -x "$BINARIO" ]] \
    || no_verificable "«$BINARIO» no es ejecutable."
for herramienta in openssl curl; do
    command -v "$herramienta" >/dev/null 2>&1 \
        || no_verificable "$herramienta no está disponible en PATH."
done
[[ -d "$FUENTE_STATIC" ]] \
    || no_verificable "falta el directorio de estáticos «$FUENTE_STATIC»."
[[ -d "$FUENTE_MODULOS" ]] \
    || no_verificable "falta el directorio de módulos «$FUENTE_MODULOS»."

# ── Secretos efímeros: se respeta lo que el llamante ya pasó ───────
JWT_SECRET="${JWT_SECRET:-$(openssl rand -hex 32)}"
ADMIN_INITIAL_PASSWORD="${ADMIN_INITIAL_PASSWORD:-$(openssl rand -base64 24 | tr -d '\n')}"
(( ${#JWT_SECRET} >= 32 )) \
    || no_verificable "JWT_SECRET tiene ${#JWT_SECRET} caracteres y el mínimo es 32."
(( ${#ADMIN_INITIAL_PASSWORD} >= 12 )) \
    || no_verificable "ADMIN_INITIAL_PASSWORD tiene ${#ADMIN_INITIAL_PASSWORD} caracteres y el mínimo es 12."

# ── Layout del directorio de trabajo ──────────────────────────────
APROOT="$TRABAJO/approot"
DATOS="$TRABAJO/data"
LOG="$TRABAJO/server.log"
PID_FILE="$TRABAJO/server.pid"

mkdir -p -- "$APROOT" "$DATOS"

# DATA_DIR «nuevo y vacío»: reutilizar una base vieja haría que el resultado
# dependa de corridas anteriores. No se borra nada: se le pide al llamante un
# directorio limpio.
if [[ -n "$(ls -A -- "$DATOS")" ]]; then
    no_verificable "DATA_DIR «$DATOS» no está vacío. Usá un directorio de trabajo nuevo."
fi

enlazar() {
    local origen="$1" destino="$2" nombre="$3"
    if [[ -e "$destino" && ! -L "$destino" ]]; then
        no_verificable "«$destino» existe y no es un enlace. Usá un directorio de trabajo nuevo."
    fi
    ln -sfn -- "$origen" "$destino"
    echo "   $nombre → $origen"
}

echo "== Montando APP_ROOT: $APROOT =="
enlazar "$FUENTE_STATIC" "$APROOT/static" "static/"
enlazar "$FUENTE_MODULOS" "$APROOT/modulos" "modulos/"
if [[ -d "$FUENTE_FRONTEND" ]]; then
    enlazar "$FUENTE_FRONTEND" "$APROOT/frontend" "frontend/"
else
    # Sin `out/` (build de Next.js no ejecutado) el frontend queda vacío: el HTML
    # del panel va embebido con `include_str!`, así que no es un fallo del
    # montaje. Se dice, no se calla.
    echo "   frontend/ omitido: no existe $FUENTE_FRONTEND"
fi

# ── Puerto libre: un puerto ocupado daría un falso verde en /health ─
ocupado() {
    ( exec 3<>"/dev/tcp/127.0.0.1/$1" ) 2>/dev/null
}

if [[ -n "${LISTEN_ADDR:-}" ]]; then
    PUERTO="${LISTEN_ADDR##*:}"
    [[ "$PUERTO" =~ ^[0-9]+$ ]] \
        || no_verificable "LISTEN_ADDR «$LISTEN_ADDR» no tiene un puerto IPv4 reconocible."
    echo "== Escucha pedida por el llamante: $LISTEN_ADDR =="
else
    PUERTO=""
    for candidato in $(seq 8080 8099); do
        if ! ocupado "$candidato"; then
            PUERTO="$candidato"
            break
        fi
    done
    [[ -n "$PUERTO" ]] \
        || no_verificable "no hay ningún puerto libre entre 8080 y 8099."
    LISTEN_ADDR="127.0.0.1:$PUERTO"
    echo "== Escucha elegida (libre): $LISTEN_ADDR =="
fi
BASE_URL="http://127.0.0.1:$PUERTO"

# ── Arranque ──────────────────────────────────────────────────────
echo "== Arrancando $BINARIO =="
echo "   JWT_SECRET: ${#JWT_SECRET} caracteres (efímero salvo que lo hayas pasado);" \
     "ADMIN_INITIAL_PASSWORD: ${#ADMIN_INITIAL_PASSWORD} (efímera salvo idem)"
: > "$LOG"
APP_ROOT="$APROOT" \
DATA_DIR="$DATOS" \
LISTEN_ADDR="$LISTEN_ADDR" \
JWT_SECRET="$JWT_SECRET" \
ADMIN_INITIAL_PASSWORD="$ADMIN_INITIAL_PASSWORD" \
    nohup -- "$BINARIO" >>"$LOG" 2>&1 &
PID_SERVIDOR=$!
echo "$PID_SERVIDOR" > "$PID_FILE"
echo "   pid $PID_SERVIDOR, log $LOG"

diagnostico() {
    echo "── Estado del proceso (pid $PID_SERVIDOR) ──" >&2
    if kill -0 "$PID_SERVIDOR" 2>/dev/null; then
        echo "sigue vivo, pero no respondió $BASE_URL/health" >&2
    else
        # `wait` sobre un hijo ya muerto devuelve SU código: se captura en vez de
        # dejarlo abortar el diagnóstico bajo `set -e`.
        local codigo_salida=0
        wait "$PID_SERVIDOR" 2>/dev/null || codigo_salida=$?
        echo "terminó. Código de salida: $codigo_salida" >&2
    fi
    echo "── Tail del log ($LOG) ──" >&2
    tail -n 60 -- "$LOG" >&2 || echo "(sin log: el proceso no dejó ninguno)" >&2
    echo "── Fin del log ──" >&2
}

# ── Espera ACOTADA de /health: plazo, no `sleep` fijo ─────────────
limite=$((SECONDS + PLAZO))
while (( SECONDS < limite )); do
    if ! kill -0 "$PID_SERVIDOR" 2>/dev/null; then
        echo "FALLA: el servidor terminó antes de responder /health." >&2
        diagnostico
        exit 1
    fi
    if curl -sf --max-time 5 "$BASE_URL/health" >/dev/null 2>&1; then
        echo "   /health → 200 tras $((SECONDS - (limite - PLAZO)))s"
        break
    fi
    sleep 1
done

if ! curl -sf --max-time 5 "$BASE_URL/health" >/dev/null 2>&1; then
    echo "FALLA: /health no respondió 200 en ${PLAZO}s." >&2
    diagnostico
    exit 1
fi

# ── El layout montado tiene que servirse de verdad ────────────────
# Con `static/` o `modulos/` mal enlazados el servidor igual responde /health y
# sirve el HTML embebido: los specs fallarían como si el producto estuviera
# roto. Se mide acá, donde el diagnóstico todavía nombra el montaje.
catalogo="$(curl -sf --max-time 10 "$BASE_URL/api/modulos" 2>/dev/null || true)"
if [[ -z "$catalogo" ]]; then
    echo "FALLA: /api/modulos no respondió 2xx — el APP_ROOT montado no sirve el catálogo." >&2
    diagnostico
    exit 1
fi
if [[ "$catalogo" != *'"path"'* ]]; then
    echo "FALLA: /api/modulos respondió sin módulos — «$APROOT/modulos» no se está leyendo." >&2
    diagnostico
    exit 1
fi

# ── Contrato para el llamante ────────────────────────────────────
ENV_FILE="$TRABAJO/env.sh"

# Comillas seguras para `source`. El valor va entre comillas simples y cada
# apóstrofo se escribe con la secuencia POSIX '\'' (cerrar, apóstrofo escapado,
# abrir): así una contraseña con `'` ni rompe el archivo ni ejecuta fragmentos
# en el paso siguiente del workflow. Se escapa en vez de rechazar porque la
# política del producto sólo pide longitud (src/config.rs:30) y una clave con
# apóstrofos es legítima; rechazarla sería una restricción nueva del lanzador.
cita_env() {
    local escapado="${1//\'/\'\\\'\'}"
    printf "'%s'" "$escapado"
}

umask 077
{
    echo "# Generado por tests/e2e/arrancar-servidor.sh — efímero, no versionar."
    echo "# Cargar con: source <este archivo>"
    echo "export E2E_BASE_URL=$(cita_env "$BASE_URL")"
    echo "export E2E_ADMIN_PASSWORD=$(cita_env "$ADMIN_INITIAL_PASSWORD")"
} > "$ENV_FILE"
chmod 600 -- "$ENV_FILE"

echo "RESULTADO: OK — servidor escuchando en $BASE_URL (pid $PID_SERVIDOR)."
echo "   source $ENV_FILE"
