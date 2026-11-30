# EduConect Rural — Servidor Backend

Plataforma educativa offline para La Guajira, Colombia.
Corre en Raspberry Pi / Orange Pi como punto de acceso WiFi.
Sirve frontend estático + API REST + SQLite + autenticación JWT + gestor de contenido.

## Stack

| Componente | Tecnología |
|---|---|
| Lenguaje | Rust (edition 2021) |
| HTTP Framework | Axum 0.8 |
| Base de datos | SQLite (rusqlite bundled) |
| Autenticación | JWT (jsonwebtoken) + bcrypt |
| Frontend | Next.js 16 static export |
| Archivos estáticos | tower-http (ServeDir) |

## Rutas API

### Públicas

| Método | Ruta | Descripción |
|--------|------|-------------|
| `GET` | `/` | Redirige a `/index.html` |
| `GET` | `/api/cursos` | Lista todos los cursos |
| `GET` | `/api/cursos/{id}` | Detalle de un curso |
| `POST` | `/api/progreso` | Guarda progreso de estudiante |
| `GET` | `/api/progreso/{usuario}` | Progreso de un estudiante |
| `POST` | `/api/usuarios` | Auto-registro de estudiante (usuario, nombre, contraseña; grado e idioma opcionales) |
| `POST` | `/api/login` | Login de cuentas de docente y estudiante. Devuelve el token con su rol |
| `GET` | `/api/quizzes` | Cuestionarios publicados |
| `GET` | `/api/quizzes/{id}/jugar` | Cuestionario para responder (sin las soluciones) |
| `/*` | (estáticos) | Frontend compilado |

### Admin (protegidas con JWT)

| Método | Ruta | Descripción |
|--------|------|-------------|
| `POST` | `/admin/login` | Login (pública) |
| `GET` | `/admin/dashboard` | Panel administrativo |
| `GET` | `/admin/estadisticas` | Estadísticas del sistema |
| `POST` | `/admin/usuarios` | Crear una cuenta de docente |
| `GET` | `/admin/usuarios` | Listar docentes |
| `PUT` | `/admin/usuarios/{id}/credencial` | Reasignar la contraseña de una cuenta que la olvidó (queda auditado) |

### Gestor de Contenido (protegidas con JWT)

| Método | Ruta | Descripción |
|--------|------|-------------|
| `GET` | `/admin/contenido/status` | Estadísticas de contenido |
| `POST` | `/admin/contenido/cursos` | Crear curso |
| `PUT` | `/admin/contenido/cursos/{id}` | Editar curso |
| `DELETE` | `/admin/contenido/cursos/{id}` | Eliminar curso |
| `POST` | `/admin/contenido/videos` | Crear video |
| `DELETE` | `/admin/contenido/videos/{id}` | Eliminar video |
| `GET` | `/admin/contenido/archivos` | Listar archivos |

### Cuenta propia (protegidas con JWT)

Cualquier cuenta autenticada, incluido el administrador del dispositivo.

| Método | Ruta | Descripción |
|--------|------|-------------|
| `GET` | `/api/usuarios/me` | Perfil propio (incluye la marca de contraseña de emergencia) |
| `PUT` | `/api/usuarios/me` | Editar el perfil propio: nombre, grado e idioma. `usuario` nunca es editable |
| `PUT` | `/api/usuarios/me/credencial` | Cambiar la contraseña propia; **exige la actual** |

### Profesor (protegidas con JWT)

| Método | Ruta | Descripción |
|--------|------|-------------|
| `GET` | `/api/profesor/estudiantes` `·` `/progreso` `·` `/reporte` `·` `/exportar` | Nómina derivada de `progreso`, estadísticas y CSV |
| `GET` | `/api/profesor/usuarios?q=` | Lista y busca estudiantes por usuario o nombre |
| `POST` | `/api/profesor/usuarios` | Crear una cuenta de estudiante (excepción: un niño que no puede registrarse) |
| `POST` | `/api/profesor/usuarios/{id}/credencial-emergencia` | Establecer una contraseña de emergencia. **No abre sesión del alumno** |
| `GET` | `/api/profesor/quizzes/{id}/participantes` | Quiénes enviaron intentos en esa actividad |
| `POST` | `/api/quizzes/{id}/responder` | Enviar un intento. **Exige sesión de estudiante**; el intento queda guardado (inmutable) |

## Variables de entorno

| Variable | Default | Descripción |
|---|---|---|
| `DB_PATH` | `data/educonect.db` | Ruta SQLite |
| `FRONTEND_PATH` | `../edu-conect-rural-dashboard/out/` | Frontend estático |
| `LISTEN_ADDR` | `0.0.0.0:8080` | Dirección y puerto |
| `JWT_SECRET` | *(default desarrollo)* | Secreto JWT |
| `RUST_LOG` | `info` | Nivel de logging |

## Tests

```bash
cargo test
# 225 tests (Linux): 73 lib + 136 bin + 13 arranque + 3 integración
```

En Windows con Smart App Control en modo *enforcement* los binarios de test recién
compilados pueden quedar bloqueados (`os error 4551`), y cinco tests de rutas de
`config` afirman separadores POSIX. En esa máquina la suite se corre desde WSL:

```bash
wsl -d Ubuntu -- bash edu-conect-rural-server/scripts/test-linux.sh
```

## Compilación ARM

```bash
docker run --rm -v $(pwd):/home/rust/src -w /home/rust/src \
  messense/rust-musl-cross:aarch64-musl cargo build --release
```

## Licencia

MIT
