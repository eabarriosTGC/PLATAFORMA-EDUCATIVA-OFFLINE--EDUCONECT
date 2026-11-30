//! Regresión del arranque: configuración (D-02) y layout portable (D-03).
//!
//! Se ejecuta el binario real, no una función: los defectos originales vivían en
//! el **orden** de las operaciones dentro de `main()` y en la resolución de rutas
//! respecto del directorio de trabajo, y solo el proceso completo los reproduce.
//!
//! Reglas de esta suite — incidente del intento anterior: una prueba quedó 30
//! minutos bloqueada contra un servidor vivo, a 0 % de CPU, y su salida nunca se
//! imprimió:
//!
//! 1. Ningún `wait`/`output` sin límite sobre el servidor. `Servidor` espera con
//!    tope, mata, y solo entonces lee la salida.
//! 2. Toda lectura de socket lleva `connect_timeout` y `set_read_timeout`.
//! 3. `Servidor` mata al hijo al salir de ámbito, incluso si una aserción entra
//!    en pánico: nunca queda un servidor huérfano ni una tubería abierta.
//! 4. **Un solo servidor a la vez en todo el target** (`turno_exclusivo`). El
//!    binario siembra el catálogo completo **antes** de abrir el listener
//!    (`main.rs`: `Database::open` precede a `TcpListener::bind`), así que trece
//!    pruebas en paralelo levantan hasta trece arranques sembrando a la vez. Bajo
//!    carga eso se pasa del tope de `/health` y seis pruebas fallan por
//!    inanición, no por un defecto del producto (L17 de
//!    `odd/tasks/usuarios-roles-y-alta.md`). El turno deja la carga del target
//!    igual al caso `--test-threads=1`, que es el que nunca falló.
//! 5. **El fallo se nombra**: el pánico del `spawn` incluye el escenario, el
//!    programa y el CWD del hijo, más el error del sistema operativo; la espera de
//!    `/health` informa motivo, intentos, última respuesta y último error de
//!    socket. Un `expect` pelado ya ocultó una causa una vez (L17).

use std::io::Read as _;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// Nombre del ejecutable, con el sufijo de la plataforma.
const BINARIO: &str = if cfg!(windows) {
    "edu-conect-rural-server.exe"
} else {
    "edu-conect-rural-server"
};

/// Tope para un proceso que **debe terminar** (arranque inválido). Si no
/// termina, es un fallo: se lo mata y la prueba falla con su salida.
const LIMITE_SALIDA: Duration = Duration::from_secs(30);

/// Tope para un arranque válido: tiempo máximo para que `/health` responda.
const LIMITE_ARRANQUE: Duration = Duration::from_secs(60);

// ── proceso hijo con muerte garantizada ─────────────────────────────

struct Servidor {
    hijo: Child,
    /// Prueba que lo lanzó. Va en todos los mensajes de fallo: es el dato que
    /// convierte «lanzar el binario» en un diagnóstico (L17).
    escenario: &'static str,
}

impl Servidor {
    /// Lanza el binario real.
    ///
    /// Un error de `spawn` es del sistema operativo, no del producto: `EAGAIN`/
    /// `ENOMEM` por presión de procesos bajo carga, `ENOENT` si el CWD o el
    /// programa no existen, `EACCES` por permisos. El pánico nombra el escenario,
    /// el programa y el CWD del hijo para que el error del sistema no quede sin
    /// contexto.
    fn lanzar(cmd: &mut Command, escenario: &'static str) -> Self {
        let hijo = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|e| {
                panic!(
                    "«{escenario}»: no se pudo lanzar el binario real: {e}\n\
                     programa: {}\n\
                     CWD del hijo: {}",
                    cmd.get_program().to_string_lossy(),
                    cmd.get_current_dir()
                        .map(|d| d.display().to_string())
                        .unwrap_or_else(|| "<el del test>".to_string()),
                )
            });
        Self { hijo, escenario }
    }

    /// `Some(estado)` si el proceso ya terminó; `None` si sigue vivo.
    fn estado_si_termino(&mut self) -> Option<ExitStatus> {
        self.hijo.try_wait().unwrap_or_else(|e| {
            panic!(
                "«{}»: no se pudo consultar el estado del hijo: {e}",
                self.escenario
            )
        })
    }

    /// Espera **acotada**. `None` si el proceso sigue vivo al cumplirse el tope.
    fn esperar_salida(&mut self, limite: Duration) -> Option<ExitStatus> {
        let tope = Instant::now() + limite;
        loop {
            match self.estado_si_termino() {
                Some(estado) => return Some(estado),
                None if Instant::now() >= tope => return None,
                None => std::thread::sleep(Duration::from_millis(50)),
            }
        }
    }

    /// `true` si el proceso ya terminó (murió o salió por su cuenta).
    fn termino(&mut self) -> bool {
        self.estado_si_termino().is_some()
    }

    /// Lee lo que el hijo alcanzó a escribir.
    ///
    /// **Solo se llama con el proceso muerto**: `read_to_end` sobre la tubería de
    /// un servidor vivo bloquea hasta que el proceso escriba y cierre, que es
    /// exactamente el bloqueo de 30 minutos del intento anterior. Por eso es
    /// privada y su único llamador externo es `matar_y_leer`, que mata primero.
    fn leer(&mut self) -> (String, String) {
        let mut out = Vec::new();
        let mut err = Vec::new();
        if let Some(mut o) = self.hijo.stdout.take() {
            let _ = o.read_to_end(&mut out);
        }
        if let Some(mut e) = self.hijo.stderr.take() {
            let _ = e.read_to_end(&mut err);
        }
        (
            String::from_utf8_lossy(&out).into_owned(),
            String::from_utf8_lossy(&err).into_owned(),
        )
    }

    /// Mata y **después** lee: el orden que impide bloquearse contra un servidor
    /// vivo. Es la única vía pública de leer la salida de un proceso que no salió.
    fn matar_y_leer(&mut self) -> (String, String) {
        let _ = self.hijo.kill();
        let _ = self.hijo.wait();
        self.leer()
    }
}

impl Drop for Servidor {
    fn drop(&mut self) {
        // Matar siempre: una aserción que entra en pánico no deja el servidor vivo.
        let _ = self.hijo.kill();
        let _ = self.hijo.wait();
    }
}

/// Ejecuta un proceso que **debe terminar** y devuelve `(estado, stdout+stderr)`.
///
/// Reemplaza a `Command::output()`: sobre un proceso que se queda sirviendo,
/// `output()` bloquea indefinidamente y sin imprimir nada. Aquí el tope es
/// explícito, el hijo se mata y la salida ya emitida se conserva como evidencia.
fn ejecutar_y_terminar(
    cmd: &mut Command,
    escenario: &'static str,
    limite: Duration,
) -> (ExitStatus, String) {
    let mut servidor = Servidor::lanzar(cmd, escenario);
    let estado = servidor.esperar_salida(limite);
    // Con `Some` el proceso ya terminó y sus tuberías están en EOF; con `None`
    // hay que matarlo antes de leer, nunca leer de un servidor vivo.
    let (out, err) = match estado {
        Some(_) => servidor.leer(),
        None => {
            let salida = servidor.matar_y_leer();
            panic!(
                "«{escenario}»: el proceso no terminó en {limite:?}: se lo mató. \
                 Un arranque inválido debe salir, no quedarse sirviendo. salida:\n{}{}",
                salida.0, salida.1
            );
        }
    };
    (
        estado.expect("estado confirmado arriba"),
        format!("{out}{err}"),
    )
}

/// Turno exclusivo de la suite: una sola prueba arranca servidores a la vez.
///
/// No es un reintento ni una espera más larga: es la cota de concurrencia de
/// este target. Sin ella, `cargo test` corre trece pruebas en paralelo y cada una
/// levanta el binario real, que siembra el catálogo completo antes de abrir el
/// listener; con la máquina además cargada, el arranque se pasó de
/// `LIMITE_ARRANQUE` y seis pruebas fallaron por inanición (reproducido: cinco
/// instancias del target a la vez, 6/13 fallos en las cinco). Con el turno la
/// carga del target es la de `--test-threads=1`, el modo que nunca falló.
///
/// Precio explícito: el target tarda la **suma** de las pruebas, no el máximo. La
/// suma es lo que ya costaba el modo `--test-threads=1` (medido con el binario
/// compilado: 46-76 s por corrida con la máquina libre, hasta 344 s con la máquina
/// ocupada por otra compilación). El turno no hace más caro ese camino: lo vuelve
/// el único.
fn turno_exclusivo() -> MutexGuard<'static, ()> {
    static TURNO: OnceLock<Mutex<()>> = OnceLock::new();
    TURNO
        .get_or_init(|| Mutex::new(()))
        .lock()
        // Una prueba que entra en pánico envenena el mutex; las demás no deben
        // caer por eso: el recurso protegido (CPU, puertos, /tmp) sigue sano.
        .unwrap_or_else(|envenenado| envenenado.into_inner())
}

fn dir_unico(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("educonect-arranque-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("crear directorio del test");
    dir
}

/// `GET` HTTP/1.1 mínimo, sin dependencias: (código, cuerpo en minúsculas).
/// Toda operación de red tiene tope: conectar y leer.
fn http_get(addr: SocketAddr, ruta: &str) -> Option<(u16, String)> {
    http_get_con_motivo(addr, ruta).ok()
}

/// Igual que `http_get`, pero conservando el **motivo** del fallo.
///
/// La diferencia importa al diagnosticar un arranque: «conectar: Connection
/// refused» dice que el listener no existe todavía, mientras que «respuesta sin
/// código HTTP» dice que el listener sí está. Un `Option` confunde las dos.
fn http_get_con_motivo(addr: SocketAddr, ruta: &str) -> Result<(u16, String), String> {
    use std::io::Write as _;

    let mut flujo = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(2))
        .map_err(|e| format!("conectar a {addr}: {e}"))?;
    flujo
        .set_read_timeout(Some(Duration::from_secs(10)))
        .map_err(|e| format!("fijar el tope de lectura: {e}"))?;
    write!(
        flujo,
        "GET {ruta} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
    )
    .map_err(|e| format!("enviar la petición: {e}"))?;
    let mut crudo = Vec::new();
    flujo
        .read_to_end(&mut crudo)
        .map_err(|e| format!("leer la respuesta: {e}"))?;
    let texto = String::from_utf8_lossy(&crudo).into_owned();
    let codigo = texto
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .ok_or_else(|| format!("respuesta sin código HTTP: {:.120}", texto))?;
    let cuerpo = texto
        .split_once("\r\n\r\n")
        .map(|(_, c)| c.to_string())
        .unwrap_or_default();
    Ok((codigo, cuerpo.to_lowercase()))
}

/// Solicitud HTTP/1.1 mínima con método y cuerpo JSON opcional: (código, cuerpo
/// tal cual, sin normalizar). Mismos topes que `http_get`.
fn http_solicitud(
    addr: SocketAddr,
    metodo: &str,
    ruta: &str,
    json: Option<&str>,
) -> Option<(u16, String)> {
    use std::io::Write as _;

    let mut flujo = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(2)).ok()?;
    flujo.set_read_timeout(Some(Duration::from_secs(10))).ok()?;
    let cuerpo = json.unwrap_or_default();
    let mut peticion = format!("{metodo} {ruta} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n");
    if json.is_some() {
        peticion.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            cuerpo.len()
        ));
    }
    peticion.push_str("\r\n");
    peticion.push_str(cuerpo);
    write!(flujo, "{peticion}").ok()?;
    let mut crudo = Vec::new();
    flujo.read_to_end(&mut crudo).ok()?;
    let texto = String::from_utf8_lossy(&crudo).into_owned();
    let codigo = texto.split_whitespace().nth(1)?.parse().ok()?;
    let cuerpo = texto
        .split_once("\r\n\r\n")
        .map(|(_, c)| c.to_string())
        .unwrap_or_default();
    Some((codigo, cuerpo))
}

/// Primer `"id": N` de una respuesta JSON del catálogo, sin dependencias.
fn primer_id(cuerpo: &str) -> Option<i64> {
    let resto = cuerpo.split_once("\"id\"")?.1.split_once(':')?.1;
    let digitos: String = resto
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digitos.parse().ok()
}

/// ¿Hay un archivo con ese nombre en algún lugar del árbol? Sirve para afirmar
/// que **no** se creó una base de datos en otro sitio.
fn contiene_archivo(dir: &Path, nombre: &str) -> bool {
    let Ok(entradas) = std::fs::read_dir(dir) else {
        return false;
    };
    for entrada in entradas.flatten() {
        let ruta = entrada.path();
        if ruta.file_name().is_some_and(|n| n == nombre) {
            return true;
        }
        if ruta.is_dir() && contiene_archivo(&ruta, nombre) {
            return true;
        }
    }
    false
}

// ── configuración inválida: falla antes de crear nada (D-02) ────────

#[test]
fn sin_jwt_secret_no_crea_directorios() {
    let _turno = turno_exclusivo();
    let base = dir_unico("sin-jwt");
    let data_dir = base.join("data");

    let (estado, todo) = ejecutar_y_terminar(
        Command::new(env!("CARGO_BIN_EXE_edu-conect-rural-server"))
            .current_dir(&base)
            .env_remove("JWT_SECRET")
            .env_remove("ADMIN_INITIAL_PASSWORD")
            .env("DATA_DIR", &data_dir)
            .env("LISTEN_ADDR", "127.0.0.1:0"),
        "sin_jwt_secret_no_crea_directorios",
        LIMITE_SALIDA,
    );

    assert!(
        !estado.success(),
        "el arranque debe fallar sin JWT_SECRET. salida:\n{todo}"
    );
    assert!(
        todo.contains("JWT_SECRET"),
        "el diagnóstico debe nombrar la variable. salida:\n{todo}"
    );
    assert!(
        !data_dir.exists(),
        "el arranque creó {} antes de validar la configuración",
        data_dir.display()
    );

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn con_configuracion_valida_crea_los_directorios() {
    let _turno = turno_exclusivo();
    let base = dir_unico("valida");
    let data_dir = base.join("data");

    let mut servidor = Servidor::lanzar(
        Command::new(env!("CARGO_BIN_EXE_edu-conect-rural-server"))
            .current_dir(&base)
            .env("JWT_SECRET", "x".repeat(48))
            .env("ADMIN_INITIAL_PASSWORD", "arranque-test-password-1234")
            .env("DATA_DIR", &data_dir)
            .env("LISTEN_ADDR", "127.0.0.1:0"),
        "con_configuracion_valida_crea_los_directorios",
    );

    // Un arranque válido se queda sirviendo: se espera el efecto observado, no
    // la salida del proceso.
    let tope = Instant::now() + LIMITE_ARRANQUE;
    let mut creado = false;
    while Instant::now() < tope {
        if data_dir.exists() {
            creado = true;
            break;
        }
        if servidor.termino() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }

    let (out, err) = servidor.matar_y_leer();

    assert!(
        creado,
        "con configuración válida el arranque debe crear {}. salida:\n{out}{err}",
        data_dir.display()
    );

    let _ = std::fs::remove_dir_all(&base);
}

// ══════════════════════════════════════════════════════════════════════
//  D-03 — layout portable: `APP_ROOT` derivada del ejecutable y `DATA_DIR`
//  resuelto por plataforma. Pruebas contra el binario real, porque el defecto
//  original (B3, `/modulos/*` 404) solo se reproduce con un proceso arrancado
//  desde un CWD distinto del de los recursos.
// ══════════════════════════════════════════════════════════════════════

fn escribir(ruta: &Path, contenido: &str) {
    std::fs::create_dir_all(ruta.parent().expect("padre de la ruta")).expect("crear directorios");
    std::fs::write(ruta, contenido).expect("escribir archivo de prueba");
}

/// Paquete de distribución mínimo con la estructura plana de D-03.A:
/// el ejecutable en la raíz, junto a `modulos/`, `static/` y `frontend/`.
fn paquete(tag: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!("educonect-d03-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);

    let app = base.join("app");
    std::fs::create_dir_all(&app).expect("crear APP_ROOT del paquete");
    std::fs::copy(
        env!("CARGO_BIN_EXE_edu-conect-rural-server"),
        app.join(BINARIO),
    )
    .expect("copiar el binario a la raíz del paquete");

    escribir(
        &app.join("modulos").join("mundo-3d-701").join("index.html"),
        "<title>Mundo 3D 701</title><p>modulo del paquete</p>",
    );
    escribir(
        &app.join("static").join("js").join("api.js"),
        "// api.js del paquete\n",
    );
    // Dashboard: el export estático se sirve como fallback desde `APP_ROOT/frontend`.
    escribir(
        &app.join("frontend").join("dashboard-test.html"),
        "<title>Dashboard del paquete</title><p>dashboard del paquete</p>",
    );

    base
}

fn puerto_libre() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("puerto libre");
    listener.local_addr().expect("addr").port()
}

/// Espera a que `/health` responda 200. En fallo devuelve el **motivo** con la
/// evidencia recogida: intentos, tiempo, última respuesta HTTP y último error de
/// socket.
///
/// La distinción que hace útil el mensaje: el binario siembra la base antes de
/// abrir el listener, así que un arranque bajo carga puede pasar todo el tope sin
/// aceptar una sola conexión. «no arrancó» a secas no distingue eso de un puerto
/// ocupado, de un CWD incorrecto o de un binario que murió.
fn esperar_arranque(
    servidor: &mut Servidor,
    addr: SocketAddr,
    limite: Duration,
) -> Result<(), String> {
    let inicio = Instant::now();
    let mut intentos: u32 = 0;
    let mut ultimo_error = String::from("todavía no se intentó conectar");
    let mut ultima_respuesta: Option<String> = None;

    loop {
        intentos += 1;
        match http_get_con_motivo(addr, "/health") {
            Ok((200, _)) => return Ok(()),
            Ok((codigo, cuerpo)) => {
                ultima_respuesta = Some(format!("código {codigo}, cuerpo «{:.120}»", cuerpo));
            }
            Err(e) => ultimo_error = e,
        }

        // Si murió, no va a responder nunca: no se espera el tope completo. El
        // hijo ya terminó, así que leer sus tuberías no puede bloquear.
        if let Some(estado) = servidor.estado_si_termino() {
            let (out, err) = servidor.leer();
            return Err(format!(
                "«{}»: el servidor salió con {estado} antes de que {addr}/health respondiera 200 \
                 (intento {intentos}, tras {:?}). salida:\n{out}{err}",
                servidor.escenario,
                inicio.elapsed()
            ));
        }
        if inicio.elapsed() >= limite {
            let respuesta = match ultima_respuesta {
                Some(r) => format!("última respuesta HTTP: {r}"),
                None => "nunca hubo respuesta HTTP (el listener no llegó a aceptar, o colgó sin \
                         contestar)"
                    .to_string(),
            };
            return Err(format!(
                "«{}»: {addr}/health no respondió 200 en {limite:?}: {intentos} intentos, {respuesta}, \
                 último error de socket: {ultimo_error}",
                servidor.escenario
            ));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Aserción de arranque con evidencia: si la espera falló, mata al hijo y falla
/// con el motivo **más** su salida. Si arrancó, el servidor sigue vivo para
/// seguir usándolo.
fn exigir_arranque(servidor: &mut Servidor, espera: Result<(), String>, contexto: &str) {
    if let Err(motivo) = espera {
        let (out, err) = servidor.matar_y_leer();
        panic!("{contexto}: {motivo}. salida:\n{out}{err}");
    }
}

fn comando_servidor(app: &Path, data: &Path, cwd: &Path, puerto: u16) -> Command {
    let mut cmd = Command::new(app.join(BINARIO));
    cmd.current_dir(cwd)
        .env_remove("APP_ROOT")
        .env("JWT_SECRET", "x".repeat(48))
        .env("ADMIN_INITIAL_PASSWORD", "d03-password-segura-1234")
        .env("DATA_DIR", data)
        .env("LISTEN_ADDR", format!("127.0.0.1:{puerto}"))
        .env("RUST_LOG", "warn");
    cmd
}

/// Los tres CWD de la prueba de aceptación de §4 de las decisiones, más el
/// **señuelo**: un CWD que contiene un `modulos/` con los mismos nombres de
/// módulo y contenido distinto. Si la resolución dependiera del CWD, el señuelo
/// ganaría en ese directorio y las cuatro respuestas dejarían de ser idénticas.
fn cwd_de_prueba(senuelo: &Path) -> Vec<PathBuf> {
    #[cfg(unix)]
    let mut cwds = vec![
        PathBuf::from("/tmp"),
        PathBuf::from("/var/tmp"),
        PathBuf::from("/home"),
    ];
    #[cfg(not(unix))]
    let mut cwds = {
        let base = std::env::temp_dir();
        vec![base.clone(), base.join("d03-a"), base.join("d03-b")]
    };
    cwds.push(senuelo.to_path_buf());
    cwds
}

/// Rutas de travesía: ninguna puede salir de `APP_ROOT` ni revelar un archivo del
/// sistema. `http_get` las envía literales, sin normalizar del lado del cliente.
const TRAVESIAS: [&str; 4] = [
    "/modulos/../../../../etc/passwd",
    "/modulos/%2e%2e/%2e%2e/%2e%2e/%2e%2e/etc/passwd",
    "/modulos/%2f..%2f..%2f..%2f..%2fetc%2fpasswd",
    "/modulos/....//....//....//....//etc/passwd",
];

/// Regla `APP_ROOT` de D-03: la raíz de aplicación es el directorio del
/// ejecutable, nunca el CWD. Mismo binario, mismo paquete, los CWD de la prueba
/// de aceptación de §4 **más un señuelo** con `modulos/` propio: los recursos
/// deben resolverse igual, incluidos `/modulos/*` (bloqueante B3), el fallback del
/// dashboard, la lista de `/api/modulos` y las travesías de ruta.
#[test]
fn app_root_no_depende_del_cwd() {
    let _turno = turno_exclusivo();
    let base = paquete("tres-cwd");
    let app = base.join("app");
    let data = base.join("data");

    let rutas = [
        ("/modulos/mundo-3d-701/", "mundo 3d 701"),
        ("/static/js/api.js", "api.js del paquete"),
        ("/dashboard-test.html", "dashboard del paquete"),
        ("/api/modulos", "mundo-3d-701"),
    ];

    // Señuelo: mismo nombre de módulo, contenido distinto, en el CWD.
    let senuelo = base.join("senuelo");
    escribir(
        &senuelo
            .join("modulos")
            .join("mundo-3d-701")
            .join("index.html"),
        "<title>Senuelo</title><p>modulo del cwd, no del paquete</p>",
    );
    escribir(
        &senuelo.join("modulos").join("mundo-3d").join("index.html"),
        "<title>Senuelo 3D</title><p>modulo del cwd</p>",
    );

    let mut por_cwd: Vec<(String, Vec<(u16, String)>)> = Vec::new();
    let mut travesias_por_cwd: Vec<(String, Vec<(u16, String)>)> = Vec::new();

    for cwd in cwd_de_prueba(&senuelo) {
        std::fs::create_dir_all(&cwd).ok();
        let puerto = puerto_libre();
        let addr: SocketAddr = format!("127.0.0.1:{puerto}").parse().expect("addr");
        let mut servidor = Servidor::lanzar(
            &mut comando_servidor(&app, &data, &cwd, puerto),
            "app_root_no_depende_del_cwd",
        );

        let espera = esperar_arranque(&mut servidor, addr, LIMITE_ARRANQUE);
        let mut respuestas = Vec::new();
        let mut travesias = Vec::new();
        if espera.is_ok() {
            for (uri, _) in rutas {
                respuestas.push(http_get(addr, uri).unwrap_or((0, String::new())));
            }
            for uri in TRAVESIAS {
                travesias.push(http_get(addr, uri).unwrap_or((0, String::new())));
            }
        }

        exigir_arranque(
            &mut servidor,
            espera,
            &format!("el paquete no arrancó desde el CWD {}", cwd.display()),
        );
        por_cwd.push((cwd.display().to_string(), respuestas));
        travesias_por_cwd.push((cwd.display().to_string(), travesias));
    }

    // El señuelo del CWD nunca gana, y ninguna travesía filtra ni sirve el
    // `modulos/` del directorio de trabajo.
    for (cwd, respuestas) in &travesias_por_cwd {
        for (ruta, (codigo, cuerpo)) in TRAVESIAS.iter().zip(respuestas.iter()) {
            assert_eq!(
                *codigo, 404,
                "{ruta} desde el CWD {cwd} devolvió {codigo}, no 404"
            );
            assert!(
                !cuerpo.contains("root:x:"),
                "{ruta} desde el CWD {cwd} filtró /etc/passwd"
            );
            assert!(
                !cuerpo.contains("modulo del cwd"),
                "{ruta} desde el CWD {cwd} sirvió el módulo del señuelo"
            );
        }
    }
    for (cwd, respuestas) in &por_cwd {
        for ((uri, _), (codigo, cuerpo)) in rutas.iter().zip(respuestas.iter()) {
            assert!(
                *codigo != 200 || !cuerpo.contains("modulo del cwd"),
                "{uri} desde el CWD {cwd} sirvió el señuelo del directorio de trabajo"
            );
        }
    }

    for (cwd, respuestas) in &por_cwd {
        for ((uri, marca), (codigo, cuerpo)) in rutas.iter().zip(respuestas.iter()) {
            assert_eq!(
                *codigo, 200,
                "{uri} respondió {codigo} desde el CWD {cwd}: la ruta no se resuelve respecto de APP_ROOT"
            );
            assert!(
                cuerpo.contains(marca),
                "{uri} desde el CWD {cwd} no sirvió el contenido de APP_ROOT: {cuerpo:.120}"
            );
        }
    }

    // Las travesías también son idénticas entre CWD.
    for (cwd, respuestas) in travesias_por_cwd.iter().skip(1) {
        assert_eq!(
            respuestas, &travesias_por_cwd[0].1,
            "la respuesta a las travesías cambió según el CWD ({cwd} vs {})",
            travesias_por_cwd[0].0
        );
    }

    // Las resoluciones son idénticas, no solo exitosas.
    for (cwd, respuestas) in por_cwd.iter().skip(1) {
        assert_eq!(
            respuestas, &por_cwd[0].1,
            "la resolución de recursos cambió según el CWD ({cwd} vs {})",
            por_cwd[0].0
        );
    }

    assert!(
        data.join("educonect.db").is_file(),
        "DATA_DIR {} no recibió la base de datos",
        data.display()
    );

    let _ = std::fs::remove_dir_all(&base);
}

/// Regla `APP_ROOT` de D-03: debe existir. Un `APP_ROOT` declarado que no existe
/// no se sustituye por el CWD ni por otro candidato: se falla y se nombra.
#[test]
fn app_root_inexistente_falla_antes_de_crear_nada() {
    let _turno = turno_exclusivo();
    let base = dir_unico("d03-app-root-ausente");
    let data_dir = base.join("data");
    let app_root = base.join("no-existe");

    let (estado, todo) = ejecutar_y_terminar(
        Command::new(env!("CARGO_BIN_EXE_edu-conect-rural-server"))
            .current_dir(&base)
            .env("APP_ROOT", &app_root)
            .env("JWT_SECRET", "x".repeat(48))
            .env("ADMIN_INITIAL_PASSWORD", "d03-password-segura-1234")
            .env("DATA_DIR", &data_dir)
            .env("LISTEN_ADDR", "127.0.0.1:0"),
        "app_root_inexistente_falla_antes_de_crear_nada",
        LIMITE_SALIDA,
    );

    assert!(
        !estado.success(),
        "un APP_ROOT inexistente no puede arrancar. salida:\n{todo}"
    );
    assert!(
        todo.contains("APP_ROOT"),
        "el diagnóstico debe nombrar APP_ROOT. salida:\n{todo}"
    );
    assert!(
        todo.contains(&app_root.to_string_lossy().to_string()),
        "el diagnóstico debe nombrar la ruta declarada {}. salida:\n{todo}",
        app_root.display()
    );
    assert!(
        !data_dir.exists(),
        "el arranque creó {} antes de validar APP_ROOT",
        data_dir.display()
    );

    let _ = std::fs::remove_dir_all(&base);
}

/// Regla `DATA_DIR` de D-03: no escribible es un fallo ruidoso, con mensaje
/// específico, **antes** de crear nada. Ni la base, ni videos, ni contenido.
#[cfg(unix)]
#[test]
fn data_dir_no_escribible_falla_antes_de_crear_nada() {
    use std::os::unix::fs::PermissionsExt;

    let _turno = turno_exclusivo();
    let base = dir_unico("d03-no-escribible");
    let data_dir = base.join("solo-lectura");
    std::fs::create_dir_all(&data_dir).expect("crear DATA_DIR del test");
    std::fs::set_permissions(&data_dir, std::fs::Permissions::from_mode(0o555))
        .expect("marcar DATA_DIR como solo lectura");

    let (estado, todo) = ejecutar_y_terminar(
        Command::new(env!("CARGO_BIN_EXE_edu-conect-rural-server"))
            .current_dir(&base)
            .env("JWT_SECRET", "x".repeat(48))
            .env("ADMIN_INITIAL_PASSWORD", "d03-password-segura-1234")
            .env("DATA_DIR", &data_dir)
            .env("LISTEN_ADDR", "127.0.0.1:0"),
        "data_dir_no_escribible_falla_antes_de_crear_nada",
        LIMITE_SALIDA,
    );

    assert!(
        !estado.success(),
        "un DATA_DIR sin permiso de escritura no puede arrancar. salida:\n{todo}"
    );
    assert!(
        todo.contains("DATA_DIR"),
        "el diagnóstico debe nombrar DATA_DIR. salida:\n{todo}"
    );
    assert!(
        todo.contains("escribible"),
        "el diagnóstico debe decir que no es escribible. salida:\n{todo}"
    );

    let contenido: Vec<_> = std::fs::read_dir(&data_dir)
        .expect("read_dir")
        .map(|e| e.expect("entrada").file_name())
        .collect();
    assert!(
        contenido.is_empty(),
        "el arranque creó {contenido:?} dentro de un DATA_DIR no escribible"
    );

    let _ = std::fs::set_permissions(&data_dir, std::fs::Permissions::from_mode(0o755));
    let _ = std::fs::remove_dir_all(&base);
}

/// Pregunta abierta de D-03: qué pasa con la base de una instalación anterior
/// cuando `DATA_DIR` deja de resolverse al viejo `./data` relativo al CWD. No
/// puede arrancar en silencio con una base nueva y vacía: sería pérdida de datos.
///
/// Decisión implementada: fallar con un mensaje que nombra la base heredada y la
/// ruta resuelta. Nunca migrar en automático ni ignorar el archivo.
#[test]
fn base_de_instalacion_anterior_no_se_abandona_en_silencio() {
    let _turno = turno_exclusivo();
    let base = dir_unico("d03-heredada");
    let heredada = base.join("data").join("educonect.db");
    escribir(&heredada, "base de datos de la instalación anterior");

    // Ni `DATA_DIR` ni `APP_ROOT` se definen: es el caso en que la resolución por
    // defecto cambió respecto de la versión anterior (`./data` relativo al CWD).
    // `HOME`/`XDG_DATA_HOME` se acotan al directorio de la prueba para que la
    // resolución por defecto no toque el perfil real del usuario que ejecuta.
    let xdg = base.join("xdg");
    let (estado, todo) = ejecutar_y_terminar(
        Command::new(env!("CARGO_BIN_EXE_edu-conect-rural-server"))
            .current_dir(&base)
            .env_remove("DATA_DIR")
            .env_remove("APP_ROOT")
            .env("XDG_DATA_HOME", &xdg)
            .env("HOME", base.join("home"))
            .env("JWT_SECRET", "x".repeat(48))
            .env("ADMIN_INITIAL_PASSWORD", "d03-password-segura-1234")
            .env("LISTEN_ADDR", "127.0.0.1:0"),
        "base_de_instalacion_anterior_no_se_abandona_en_silencio",
        LIMITE_SALIDA,
    );

    assert!(
        !estado.success(),
        "el arranque debe fallar para no dejar la base anterior huérfana. salida:\n{todo}"
    );
    assert!(
        todo.contains("DATA_DIR"),
        "el diagnóstico debe nombrar DATA_DIR. salida:\n{todo}"
    );
    assert!(
        todo.contains(&heredada.to_string_lossy().to_string()),
        "el diagnóstico debe nombrar la base heredada {}. salida:\n{todo}",
        heredada.display()
    );

    // Nada se creó: ni videos, ni contenido, ni base nueva, ni el perfil.
    let hermanos: Vec<_> = std::fs::read_dir(base.join("data"))
        .expect("read_dir")
        .map(|e| {
            e.expect("entrada")
                .file_name()
                .to_string_lossy()
                .to_string()
        })
        .collect();
    assert_eq!(
        hermanos,
        vec!["educonect.db".to_string()],
        "el intento dejó archivos nuevos junto a la base heredada"
    );
    assert!(
        !xdg.exists(),
        "el intento creó la raíz de datos por defecto {}",
        xdg.display()
    );

    let _ = std::fs::remove_dir_all(&base);
}

/// Escape hatch de la prueba anterior, y prueba de que **no hay pérdida de datos
/// silenciosa**: con `DATA_DIR` declarada la elección es explícita, el arranque
/// usa ese archivo y no crea una base nueva en otra parte.
///
/// El archivo heredado se escribe con contenido que no es SQLite a propósito: si
/// el arranque lo usa, tiene que fallar; si lo ignorara y creara una base nueva,
/// arrancaría sirviendo. Arrancar sirviendo sería la pérdida de datos.
#[test]
fn data_dir_declarada_usa_la_base_existente_y_no_crea_otra() {
    let _turno = turno_exclusivo();
    let base = dir_unico("d03-reutiliza");
    let data_dir = base.join("data");
    let heredada = data_dir.join("educonect.db");
    let contenido = b"base de datos de la instalacion anterior";
    escribir(&heredada, &String::from_utf8_lossy(contenido));

    let mut comando = Command::new(env!("CARGO_BIN_EXE_edu-conect-rural-server"));
    comando
        .current_dir(&base)
        .env("DATA_DIR", &data_dir)
        .env("JWT_SECRET", "x".repeat(48))
        .env("ADMIN_INITIAL_PASSWORD", "d03-password-segura-1234")
        .env("LISTEN_ADDR", "127.0.0.1:0");
    comando.env_remove("APP_ROOT");

    let (estado, todo) = ejecutar_y_terminar(
        &mut comando,
        "data_dir_declarada_usa_la_base_existente_y_no_crea_otra",
        LIMITE_SALIDA,
    );

    assert!(
        !estado.success(),
        "con DATA_DIR declarada, el arranque debe usar la base existente. salida:\n{todo}"
    );
    assert!(
        !todo.contains("escuchando"),
        "el arranque ignoró la base existente y sirvió con una base nueva. salida:\n{todo}"
    );
    assert_eq!(
        std::fs::read(&heredada).expect("leer la base heredada"),
        contenido,
        "el intento modificó la base de la instalación anterior"
    );

    let _ = std::fs::remove_dir_all(&base);
}

/// Regla `DATA_DIR` de D-03, cara positiva de la prueba anterior: con `DATA_DIR`
/// declarada y una base **sí** válida, el progreso escrito antes de un reinicio
/// sigue ahí después, y no apareció una base nueva bajo `HOME`.
///
/// Es la prueba de que la resolución por plataforma no creó dos bases: una por el
/// camino declarado y otra por el default del perfil.
#[test]
fn data_dir_declarada_reutiliza_misma_base_sin_crear_otra() {
    let _turno = turno_exclusivo();
    let base = paquete("reutiliza-misma");
    let app = base.join("app");
    let data = base.join("data");
    let home = base.join("home");
    let cwd = base.join("cwd");
    std::fs::create_dir_all(&home).expect("crear HOME del test");
    std::fs::create_dir_all(&cwd).expect("crear CWD del test");

    // Primer arranque: escribe progreso por la API.
    let puerto = puerto_libre();
    let addr: SocketAddr = format!("127.0.0.1:{puerto}").parse().expect("addr");
    let mut cmd = comando_servidor(&app, &data, &cwd, puerto);
    cmd.env("HOME", &home).env_remove("XDG_DATA_HOME");
    let mut servidor = Servidor::lanzar(
        &mut cmd,
        "data_dir_declarada_reutiliza_misma_base_sin_crear_otra",
    );

    let espera = esperar_arranque(&mut servidor, addr, LIMITE_ARRANQUE);
    exigir_arranque(
        &mut servidor,
        espera,
        "el paquete no arrancó con DATA_DIR declarada",
    );

    let (codigo, catalogo) =
        http_solicitud(addr, "GET", "/api/cursos", None).expect("GET /api/cursos");
    assert_eq!(codigo, 200, "GET /api/cursos respondió {codigo}");
    let curso_id = primer_id(&catalogo).expect("el catálogo sembrado debe traer al menos un curso");

    let cuerpo = format!("{{\"usuario\":\"ana\",\"curso_id\":{curso_id},\"porcentaje\":42.5}}");
    let (codigo, respuesta) =
        http_solicitud(addr, "POST", "/api/progreso", Some(&cuerpo)).expect("POST /api/progreso");
    let (out, err) = servidor.matar_y_leer();
    assert_eq!(
        codigo, 201,
        "POST /api/progreso respondió {codigo}: {respuesta:.200}\n{out}{err}"
    );

    // Segundo arranque: el mismo DATA_DIR, otro puerto (el anterior puede estar
    // en TIME_WAIT; lo que se prueba es la base, no el socket).
    let puerto = puerto_libre();
    let addr: SocketAddr = format!("127.0.0.1:{puerto}").parse().expect("addr");
    let mut cmd = comando_servidor(&app, &data, &cwd, puerto);
    cmd.env("HOME", &home).env_remove("XDG_DATA_HOME");
    let mut servidor = Servidor::lanzar(
        &mut cmd,
        "data_dir_declarada_reutiliza_misma_base_sin_crear_otra",
    );

    let espera = esperar_arranque(&mut servidor, addr, LIMITE_ARRANQUE);
    exigir_arranque(
        &mut servidor,
        espera,
        "el paquete no volvió a arrancar sobre el mismo DATA_DIR",
    );

    let (codigo, progreso) =
        http_solicitud(addr, "GET", "/api/progreso/ana", None).expect("GET /api/progreso/ana");
    let (out, err) = servidor.matar_y_leer();

    assert_eq!(
        codigo, 200,
        "GET /api/progreso/ana respondió {codigo}\n{out}{err}"
    );
    assert!(
        progreso.contains("ana") && progreso.contains("42.5"),
        "el progreso escrito antes del reinicio no sobrevivió: {progreso:.300}\n{out}{err}"
    );
    assert!(
        data.join("educonect.db").is_file(),
        "la base no quedó en DATA_DIR ({})",
        data.display()
    );
    assert!(
        !contiene_archivo(&home, "educonect.db"),
        "apareció una base nueva bajo HOME ({}): la raíz declarada no fue la única que se usó",
        home.display()
    );

    let _ = std::fs::remove_dir_all(&base);
}

/// Endurecimiento de la guardia de base heredada (A3 de la verificación
/// independiente): un `data/` heredado **ilegible** hacía que `is_file()`
/// devolviera `false` y el proceso arrancara con una base nueva y vacía.
/// Cualquier error que no sea «no existe» debe fallar nombrando la ruta.
#[cfg(unix)]
#[test]
fn base_heredada_dir_ilegible_no_arranca_vacia() {
    use std::os::unix::fs::PermissionsExt;

    let _turno = turno_exclusivo();
    let base = dir_unico("d03-heredada-ilegible");
    let heredado = base.join("data");
    escribir(
        &heredado.join("educonect.db"),
        "base de datos de la instalación anterior",
    );
    // Intransitable para cualquiera que no sea root u otro dueño con permiso.
    std::fs::set_permissions(&heredado, std::fs::Permissions::from_mode(0o000))
        .expect("marcar data/ como intransitable");

    // root atraviesa el 0000: el caso no se puede reproducir. Se declara, no se
    // finge haberlo probado.
    if std::fs::metadata(heredado.join("educonect.db")).is_ok() {
        std::fs::set_permissions(&heredado, std::fs::Permissions::from_mode(0o755)).ok();
        let _ = std::fs::remove_dir_all(&base);
        eprintln!("OMITIDA: el usuario es root (o equivalente), 0000 no impide el sondeo");
        return;
    }

    let xdg = base.join("xdg");
    let (estado, todo) = ejecutar_y_terminar(
        Command::new(env!("CARGO_BIN_EXE_edu-conect-rural-server"))
            .current_dir(&base)
            .env_remove("DATA_DIR")
            .env_remove("APP_ROOT")
            .env("XDG_DATA_HOME", &xdg)
            .env("HOME", base.join("home"))
            .env("JWT_SECRET", "x".repeat(48))
            .env("ADMIN_INITIAL_PASSWORD", "d03-password-segura-1234")
            .env("LISTEN_ADDR", "127.0.0.1:0"),
        "base_heredada_dir_ilegible_no_arranca_vacia",
        LIMITE_SALIDA,
    );

    // Restaurar permisos antes de afirmar nada: el directorio es del test.
    std::fs::set_permissions(&heredado, std::fs::Permissions::from_mode(0o755))
        .expect("restaurar permisos del data/ del test");

    assert!(
        !estado.success(),
        "un data/ heredado ilegible no puede dejar arrancar una base vacía. salida:\n{todo}"
    );
    assert!(
        todo.contains(&heredado.to_string_lossy().to_string()),
        "el diagnóstico debe nombrar el directorio heredado ilegible {}. salida:\n{todo}",
        heredado.display()
    );
    assert!(
        todo.contains("DATA_DIR"),
        "el diagnóstico debe nombrar DATA_DIR. salida:\n{todo}"
    );
    assert!(
        !xdg.exists(),
        "el intento creó la raíz de datos por defecto {} sin poder descartar la base heredada",
        xdg.display()
    );

    let _ = std::fs::remove_dir_all(&base);
}

// ══════════════════════════════════════════════════════════════════════
//  D-04 / T10 — identidad de fila del diccionario.
//  `diccionario` nació sin restricción única (seeds/006), así que su
//  `INSERT OR IGNORE` no ignoraba nada y cada arranque apilaba el catálogo
//  completo (~21.800 filas). El defecto solo se ve arrancando el binario real
//  DOS veces sobre el mismo `DATA_DIR`, que es lo que hace esta suite.
// ══════════════════════════════════════════════════════════════════════

/// Índice único que define la identidad de fila de `diccionario`.
const IDX_DICCIONARIO: &str = "idx_diccionario_identidad";

/// Arranca el binario real hasta que `/health` responde y lo mata. Devuelve la
/// salida ya leída, para usarla como evidencia si el arranque no llega a servir.
///
/// Nada de `output()`: el servidor se queda sirviendo y `output()` bloquea
/// indefinidamente contra una tubería abierta (ver cabecera de la suite).
fn arrancar_y_parar(base: &Path, escenario: &'static str) -> String {
    let data = base.join("data");
    let puerto = puerto_libre();
    let addr: SocketAddr = format!("127.0.0.1:{puerto}").parse().expect("addr");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_edu-conect-rural-server"));
    cmd.current_dir(base)
        .env_remove("APP_ROOT")
        .env("JWT_SECRET", "x".repeat(48))
        .env("ADMIN_INITIAL_PASSWORD", "d04-password-segura-1234")
        .env("DATA_DIR", &data)
        .env("LISTEN_ADDR", format!("127.0.0.1:{puerto}"))
        .env("RUST_LOG", "warn");
    let mut servidor = Servidor::lanzar(&mut cmd, escenario);

    let espera = esperar_arranque(&mut servidor, addr, LIMITE_ARRANQUE);
    let (out, err) = servidor.matar_y_leer();
    let salida = format!("{out}{err}");
    if let Err(motivo) = espera {
        panic!(
            "el arranque sobre {} no llegó a servir /health: {motivo}. salida:\n{salida}",
            data.display()
        );
    }
    salida
}

/// Conexión de diagnóstico a la base del test. El servidor ya está muerto: se
/// mide después de matarlo, nunca contra un proceso vivo.
fn abrir_db(base: &Path) -> rusqlite::Connection {
    let ruta = base.join("data").join("educonect.db");
    rusqlite::Connection::open(&ruta)
        .unwrap_or_else(|e| panic!("abrir {} para medir: {e}", ruta.display()))
}

fn contar(conn: &rusqlite::Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |fila| fila.get(0))
        .unwrap_or_else(|e| panic!("medir «{sql}»: {e}"))
}

/// Ids de `diccionario`, ordenados: la evidencia de qué filas sobrevivieron.
fn ids_diccionario(conn: &rusqlite::Connection) -> Vec<i64> {
    let mut stmt = conn
        .prepare("SELECT id FROM diccionario ORDER BY id")
        .expect("preparar la lectura de ids");
    stmt.query_map([], |fila| fila.get::<_, i64>(0))
        .expect("consultar ids")
        .collect::<Result<Vec<_>, _>>()
        .expect("leer ids")
}

/// Filas de `diccionario` en el estado actual de la base: (total, ids).
fn medir_diccionario(base: &Path) -> (i64, Vec<i64>) {
    let conn = abrir_db(base);
    let total = contar(&conn, "SELECT COUNT(*) FROM diccionario");
    let ids = ids_diccionario(&conn);
    (total, ids)
}

/// Defecto de D-04 medido por el binario real: dos arranques sobre el mismo
/// `DATA_DIR` deben dejar exactamente las mismas filas del diccionario.
///
/// Además de la igualdad de conteo, se afirma lo que la reparación garantiza:
/// ninguna identidad `(palabra, tipo, categoria)` repetida, y el `id` que
/// sobrevive es el mínimo de su grupo (lo que prueba que no se reescribieron
/// filas ni se reinsertaron con ids nuevos).
#[test]
fn diccionario_no_crece_entre_arranques() {
    let _turno = turno_exclusivo();
    let base = dir_unico("d04-diccionario-conteo");

    arrancar_y_parar(&base, "diccionario_no_crece_entre_arranques");
    let (total1, ids1) = medir_diccionario(&base);

    // Segundo arranque: MISMA base, mismo DATA_DIR.
    let salida = arrancar_y_parar(&base, "diccionario_no_crece_entre_arranques");
    let (total2, ids2) = medir_diccionario(&base);

    let grupos_repetidos;
    let filas_que_no_son_minimas;
    {
        let conn = abrir_db(&base);
        grupos_repetidos = contar(
            &conn,
            "SELECT COUNT(*) FROM ( \
                 SELECT 1 FROM diccionario GROUP BY palabra, tipo, categoria HAVING COUNT(*) > 1 \
             )",
        );
        filas_que_no_son_minimas = contar(
            &conn,
            "SELECT COUNT(*) FROM diccionario d WHERE d.id <> ( \
                 SELECT MIN(id) FROM diccionario \
                 WHERE palabra = d.palabra AND tipo = d.tipo AND categoria = d.categoria \
             )",
        );
    }

    assert!(
        total1 > 0,
        "el primer arranque no sembró el diccionario: la prueba no mide nada"
    );
    assert_eq!(
        total2,
        total1,
        "el segundo arranque duplicó el diccionario: {total1} filas después del primero, \
         {total2} después del segundo (delta {}). salida del segundo arranque:\n{salida}",
        total2 - total1
    );
    assert_eq!(
        ids2, ids1,
        "el segundo arranque cambió las filas del diccionario sin cambiar el conteo: \
         se borraron o reinsertaron filas en un arranque que debe ser idempotente"
    );
    assert_eq!(
        grupos_repetidos, 0,
        "{grupos_repetidos} identidades (palabra, tipo, categoria) tienen más de una fila"
    );
    assert_eq!(
        filas_que_no_son_minimas, 0,
        "{filas_que_no_son_minimas} filas conservaron un id distinto del mínimo de su grupo"
    );

    let _ = std::fs::remove_dir_all(&base);
}

/// Cara de reparación de la misma regla: una base creada por la versión anterior
/// (sin índice único) ya trae duplicados. El arranque los elimina conservando el
/// `id` mínimo de cada grupo y deja el índice creado, sin fallar por existir ya.
#[test]
fn diccionario_deduplica_al_arrancar_conservando_el_id_minimo() {
    let _turno = turno_exclusivo();
    let base = dir_unico("d04-diccionario-dedupe");

    arrancar_y_parar(
        &base,
        "diccionario_deduplica_al_arrancar_conservando_el_id_minimo",
    );
    let (total_limpio, _) = medir_diccionario(&base);

    // Reproducir la base heredada: sin el índice único y con filas repetidas
    // (lo que la versión anterior acumulaba en cada arranque).
    {
        let conn = abrir_db(&base);
        let sql = format!(
            "DROP INDEX IF EXISTS {IDX_DICCIONARIO}; \
             INSERT INTO diccionario (palabra, definicion, tipo, categoria) \
             SELECT palabra, definicion, tipo, categoria FROM diccionario LIMIT 500;"
        );
        conn.execute_batch(&sql)
            .expect("reproducir el estado heredado de la base");
    }
    let (total_heredado, _) = medir_diccionario(&base);
    assert_eq!(
        total_heredado,
        total_limpio + 500,
        "la reproducción del estado heredado no agregó las filas repetidas"
    );

    // Los ids que DEBEN sobrevivir: el mínimo de cada identidad.
    let minimos: Vec<i64> = {
        let conn = abrir_db(&base);
        let mut stmt = conn
            .prepare("SELECT MIN(id) FROM diccionario GROUP BY palabra, tipo, categoria ORDER BY 1")
            .expect("preparar los mínimos");
        stmt.query_map([], |fila| fila.get::<_, i64>(0))
            .expect("consultar los mínimos")
            .collect::<Result<Vec<_>, _>>()
            .expect("leer los mínimos")
    };

    let salida = arrancar_y_parar(
        &base,
        "diccionario_deduplica_al_arrancar_conservando_el_id_minimo",
    );
    let (total_reparado, ids) = medir_diccionario(&base);

    let indice_presente;
    let indice_unico;
    let rechaza_duplicado;
    {
        let conn = abrir_db(&base);
        indice_presente = contar(
            &conn,
            &format!(
                "SELECT COUNT(*) FROM sqlite_master \
                 WHERE type = 'index' AND name = '{IDX_DICCIONARIO}'"
            ),
        );
        indice_unico = contar(
            &conn,
            &format!(
                "SELECT COUNT(*) FROM pragma_index_list('diccionario') \
                 WHERE name = '{IDX_DICCIONARIO}' AND \"unique\" = 1"
            ),
        );
        // Con el índice único puesto, la identidad ya no admite otra fila: es la
        // razón por la que el OR IGNORE del seed por fin ignora.
        rechaza_duplicado = conn
            .execute(
                "INSERT INTO diccionario (palabra, tipo, categoria) \
                 SELECT palabra, tipo, categoria FROM diccionario LIMIT 1",
                [],
            )
            .is_err();
    }

    assert_eq!(
        ids, minimos,
        "la deduplicación no conservó el id mínimo de cada (palabra, tipo, categoria). \
         salida del arranque reparador:\n{salida}"
    );
    assert_eq!(
        total_reparado, total_limpio,
        "tras reparar quedaron {total_reparado} filas y la base limpia tenía {total_limpio}"
    );
    assert_eq!(
        indice_presente, 1,
        "el arranque no recreó el índice único {IDX_DICCIONARIO}"
    );
    assert_eq!(indice_unico, 1, "{IDX_DICCIONARIO} no es único");
    assert!(
        rechaza_duplicado,
        "el índice único no rechaza una identidad (palabra, tipo, categoria) repetida"
    );

    let _ = std::fs::remove_dir_all(&base);
}

/// Marca que llevan las filas repetidas de la base heredada en la prueba de FTS:
/// un único token, para poder preguntarle al índice si todavía las responde.
const MARCA_FTS: &str = "marcadorbasura";

/// S6, cara de motor de búsqueda: deduplicar no basta si el índice FTS sigue
/// respondiendo con filas que ya no existen. Tras reparar una base heredada, el
/// índice debe reflejar exactamente el catálogo, no tener entradas huérfanas y
/// pasar su propio `integrity-check`.
#[test]
fn diccionario_fts_queda_consistente_tras_deduplicar() {
    let _turno = turno_exclusivo();
    let base = dir_unico("d04-diccionario-fts");

    arrancar_y_parar(&base, "diccionario_fts_queda_consistente_tras_deduplicar");
    let (total_limpio, _) = medir_diccionario(&base);

    // Base heredada: sin el índice único y con filas repetidas cuya definición
    // lleva la marca, para distinguirlas por MATCH después.
    {
        let conn = abrir_db(&base);
        let sql = format!(
            "DROP INDEX IF EXISTS {IDX_DICCIONARIO}; \
             INSERT INTO diccionario (palabra, definicion, tipo, categoria) \
             SELECT palabra, '{MARCA_FTS}', tipo, categoria FROM diccionario LIMIT 500;"
        );
        conn.execute_batch(&sql)
            .expect("reproducir el estado heredado de la base");
    }

    // Confirmar el estado ANTES de medir: las 500 filas marcadas existen y el
    // índice ya las responde. Sin esta confirmación, un 0 después del arranque
    // podría significar que la sonda no mide nada.
    {
        let conn = abrir_db(&base);
        let en_tabla = contar(
            &conn,
            &format!("SELECT COUNT(*) FROM diccionario WHERE definicion = '{MARCA_FTS}'"),
        );
        let en_fts = contar(
            &conn,
            &format!(
                "SELECT COUNT(*) FROM diccionario_fts WHERE diccionario_fts MATCH '{MARCA_FTS}'"
            ),
        );
        assert_eq!(
            en_tabla, 500,
            "la reproducción del estado heredado no insertó las 500 filas marcadas"
        );
        assert_eq!(
            en_fts, en_tabla,
            "antes de reparar, el índice FTS debería responder las {en_tabla} filas marcadas; \
             respondió {en_fts}, así que la sonda de MATCH no está midiendo el índice"
        );
    }

    let salida = arrancar_y_parar(&base, "diccionario_fts_queda_consistente_tras_deduplicar");
    let (total_reparado, _) = medir_diccionario(&base);

    let filas_fts;
    let huerfanas;
    let marcas_en_fts;
    let integridad;
    {
        let conn = abrir_db(&base);
        // Tres vistas complementarias del índice. Ojo: con una tabla FTS5 de
        // contenido externo (`content='diccionario'`) solo la consulta MATCH
        // detecta entradas obsoletas; el conteo total, el LEFT JOIN y el propio
        // `integrity-check` leen la tabla de contenido y no ven una entrada
        // huérfana (comprobado con un índice contaminado a mano). Por eso la
        // aserción que sostiene esta prueba es `marcas_en_fts`.
        filas_fts = contar(&conn, "SELECT COUNT(*) FROM diccionario_fts");
        // Entradas del índice cuyo rowid ya no tiene fila en el catálogo.
        huerfanas = contar(
            &conn,
            "SELECT COUNT(*) FROM diccionario_fts f \
             LEFT JOIN diccionario d ON d.id = f.rowid WHERE d.id IS NULL",
        );
        marcas_en_fts = contar(
            &conn,
            &format!(
                "SELECT COUNT(*) FROM diccionario_fts WHERE diccionario_fts MATCH '{MARCA_FTS}'"
            ),
        );
        integridad = conn.execute(
            "INSERT INTO diccionario_fts(diccionario_fts) VALUES('integrity-check')",
            [],
        );
    }

    assert_eq!(
        total_reparado, total_limpio,
        "tras reparar quedaron {total_reparado} filas y la base limpia tenía {total_limpio}"
    );
    assert_eq!(
        filas_fts, total_reparado,
        "el índice FTS quedó con {filas_fts} filas y el catálogo con {total_reparado}. \
         salida del arranque reparador:\n{salida}"
    );
    assert_eq!(
        huerfanas, 0,
        "{huerfanas} entradas del índice FTS apuntan a ids que ya no existen en el diccionario"
    );
    assert_eq!(
        marcas_en_fts, 0,
        "el buscador todavía responde {marcas_en_fts} filas borradas por la deduplicación: \
         el índice FTS no se reconstruyó tras el borrado"
    );
    assert!(
        integridad.is_ok(),
        "el integrity-check de diccionario_fts falló: {:?}",
        integridad.err()
    );

    let _ = std::fs::remove_dir_all(&base);
}

/// S6, cara de identidad: `(palabra, tipo, categoria)` no puede fusionar filas
/// legítimas de la misma palabra. `seeds/006_diccionarios.sql` trae `leer` tres
/// veces — verbo de `general`, sinónimo y verbo de la lista de `verbos` — y las
/// tres son legítimas. Con `palabra` como identidad habría sobrevivido una sola:
/// es exactamente la razón por la que se rechazó (decisión L6).
#[test]
fn diccionario_conserva_las_identidades_legitimas_de_una_misma_palabra() {
    let _turno = turno_exclusivo();
    let base = dir_unico("d04-diccionario-leer");

    arrancar_y_parar(
        &base,
        "diccionario_conserva_las_identidades_legitimas_de_una_misma_palabra",
    );

    let identidades: Vec<(String, String)> = {
        let conn = abrir_db(&base);
        let mut stmt = conn
            .prepare(
                "SELECT tipo, categoria FROM diccionario WHERE palabra = 'leer' \
                 ORDER BY categoria, tipo",
            )
            .expect("preparar las identidades de 'leer'");
        stmt.query_map([], |fila| {
            Ok((fila.get::<_, String>(0)?, fila.get::<_, String>(1)?))
        })
        .expect("consultar las identidades de 'leer'")
        .collect::<Result<Vec<_>, _>>()
        .expect("leer las identidades de 'leer'")
    };

    assert_eq!(
        identidades,
        vec![
            ("verbo".to_string(), "general".to_string()),
            ("sinónimo".to_string(), "sinonimos".to_string()),
            ("verbo".to_string(), "verbos".to_string()),
        ],
        "la migración fusionó filas legítimas de 'leer': la identidad \
         (palabra, tipo, categoria) debe conservar las tres que trae el seed"
    );

    let _ = std::fs::remove_dir_all(&base);
}
