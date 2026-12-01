use crate::db::{propietario_reclamable, Database, DbError, MENSAJE_USUARIO_RESERVADO};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

const TIPOS: &[&str] = &["choice", "truefalse", "multi", "order", "numeric", "fill"];
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreguntaQuiz {
    #[serde(rename = "type")]
    pub tipo: String,
    pub text: String,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub items: Vec<String>,
    #[serde(default)]
    pub answer: serde_json::Value,
    #[serde(default)]
    pub answers: Vec<usize>,
    #[serde(default = "tiempo_default")]
    pub time: u32,
    #[serde(default)]
    pub accepted: Vec<String>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub tol: Option<f64>,
}
fn tiempo_default() -> u32 {
    20
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuizPayload {
    pub titulo: String,
    #[serde(default)]
    pub descripcion: String,
    #[serde(default = "tema_default")]
    pub tema: String,
    pub preguntas: Vec<PreguntaQuiz>,
    /// S17: cuántos intentos admite la actividad. `None` = los que el alumno
    /// quiera; `Some(1)` = un solo intento.
    #[serde(default)]
    pub intentos_permitidos: Option<i64>,
    /// S18: si al terminar se muestran las respuestas correctas. Apagado, el
    /// alumno ve solo su puntaje (y el servidor no manda el detalle).
    #[serde(default)]
    pub mostrar_respuestas: bool,
}
fn tema_default() -> String {
    "General".into()
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Quiz {
    pub id: i64,
    pub titulo: String,
    pub descripcion: String,
    pub tema: String,
    pub preguntas: Vec<PreguntaQuiz>,
    pub propietario: String,
    pub creado_en: String,
    pub actualizado_en: String,
    /// S17: `None` = intentos ilimitados.
    pub intentos_permitidos: Option<i64>,
    /// S18: si el alumno ve las respuestas correctas al terminar.
    pub mostrar_respuestas: bool,
}
#[derive(Debug, Clone, Serialize)]
pub struct QuizResumen {
    pub id: i64,
    pub titulo: String,
    pub descripcion: String,
    pub tema: String,
    pub total_preguntas: usize,
    pub actualizado_en: String,
    pub publicado: bool,
}

#[derive(Debug, Deserialize)]
pub struct PublicacionQuiz {
    pub publicado: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PreguntaPublica {
    #[serde(rename = "type")]
    pub tipo: String,
    pub text: String,
    pub options: Vec<String>,
    pub items: Vec<String>,
    pub time: u32,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct QuizPublico {
    pub id: i64,
    pub titulo: String,
    pub descripcion: String,
    pub tema: String,
    pub preguntas: Vec<PreguntaPublica>,
}

#[derive(Debug, Deserialize)]
pub struct EntregaQuiz {
    pub respuestas: Vec<serde_json::Value>,
}

#[derive(Debug, Serialize)]
pub struct ResultadoQuiz {
    pub correctas: usize,
    pub total: usize,
    pub porcentaje: u32,
    pub detalle: Vec<bool>,
}

impl Quiz {
    pub fn para_estudiante(&self) -> QuizPublico {
        QuizPublico {
            id: self.id,
            titulo: self.titulo.clone(),
            descripcion: self.descripcion.clone(),
            tema: self.tema.clone(),
            preguntas: self
                .preguntas
                .iter()
                .map(|q| PreguntaPublica {
                    tipo: q.tipo.clone(),
                    text: q.text.clone(),
                    options: q.options.clone(),
                    items: q.items.clone(),
                    time: q.time,
                    min: q.min,
                    max: q.max,
                })
                .collect(),
        }
    }

    pub fn calificar(&self, entrega: &EntregaQuiz) -> ResultadoQuiz {
        let detalle: Vec<bool> = self
            .preguntas
            .iter()
            .enumerate()
            .map(|(i, q)| respuesta_correcta(q, entrega.respuestas.get(i)))
            .collect();
        let correctas = detalle.iter().filter(|v| **v).count();
        let total = detalle.len();
        ResultadoQuiz {
            correctas,
            total,
            porcentaje: (correctas as u32)
                .checked_mul(100)
                .and_then(|n| n.checked_div(total as u32))
                .unwrap_or(0),
            detalle,
        }
    }
}

fn respuesta_correcta(q: &PreguntaQuiz, recibida: Option<&serde_json::Value>) -> bool {
    let Some(recibida) = recibida else {
        return false;
    };
    match q.tipo.as_str() {
        "choice" | "truefalse" => recibida.as_u64() == q.answer.as_u64(),
        "multi" => {
            let mut actual: Vec<usize> = recibida
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_u64().and_then(|n| usize::try_from(n).ok()))
                .collect();
            let mut esperada = q.answers.clone();
            actual.sort_unstable();
            actual.dedup();
            esperada.sort_unstable();
            actual == esperada
        }
        "order" => recibida.as_array().is_some_and(|a| {
            a.iter()
                .filter_map(|v| v.as_str())
                .eq(q.items.iter().map(String::as_str))
                && a.len() == q.items.len()
        }),
        "fill" => recibida.as_str().is_some_and(|v| {
            let v = v.trim().to_lowercase();
            q.answer
                .as_str()
                .is_some_and(|a| a.trim().to_lowercase() == v)
                || q.accepted.iter().any(|a| a.trim().to_lowercase() == v)
        }),
        "numeric" => recibida.as_f64().is_some_and(|v| {
            q.answer
                .as_f64()
                .is_some_and(|a| (v - a).abs() <= q.tol.unwrap_or(0.0))
        }),
        _ => false,
    }
}

pub fn validar(p: &QuizPayload) -> Result<(), DbError> {
    if p.titulo.trim().is_empty() || p.titulo.chars().count() > 160 {
        return Err(DbError::Validacion(
            "El título debe tener entre 1 y 160 caracteres".into(),
        ));
    }
    if p.preguntas.is_empty() || p.preguntas.len() > 100 {
        return Err(DbError::Validacion(
            "Debe contener entre 1 y 100 preguntas".into(),
        ));
    }
    if p.tema.trim().is_empty() || p.tema.chars().count() > 80 {
        return Err(DbError::Validacion(
            "El tema debe tener entre 1 y 80 caracteres".into(),
        ));
    }
    if p.descripcion.chars().count() > 500 {
        return Err(DbError::Validacion(
            "La descripción no puede superar 500 caracteres".into(),
        ));
    }
    // S17: `None` es «los intentos que el alumno quiera»; un número tiene que ser
    // un techo real. 0 no es «uno ni ninguno»: es un cuestionario imposible.
    if let Some(intentos) = p.intentos_permitidos {
        if !(1..=100).contains(&intentos) {
            return Err(DbError::Validacion(
                "El campo 'intentos_permitidos' debe estar entre 1 y 100, \
                 o vacío para intentos ilimitados"
                    .into(),
            ));
        }
    }
    for (i, q) in p.preguntas.iter().enumerate() {
        if !TIPOS.contains(&q.tipo.as_str()) {
            return Err(DbError::Validacion(format!(
                "Tipo inválido en la pregunta {}",
                i + 1
            )));
        }
        if q.text.trim().is_empty() || q.text.chars().count() > 500 {
            return Err(DbError::Validacion(format!(
                "Texto inválido en la pregunta {}",
                i + 1
            )));
        }
        if !(5..=300).contains(&q.time) {
            return Err(DbError::Validacion(format!(
                "Tiempo fuera de rango en la pregunta {}",
                i + 1
            )));
        }
        if matches!(q.tipo.as_str(), "choice" | "truefalse" | "multi") && q.options.len() < 2 {
            return Err(DbError::Validacion(format!(
                "Faltan opciones en la pregunta {}",
                i + 1
            )));
        }
        if matches!(q.tipo.as_str(), "choice" | "truefalse" | "multi") {
            validar_textos(&q.options, i, "opciones")?;
        }
        if q.tipo == "truefalse"
            && (q.options.len() != 2
                || q.options[0] != "Verdadero"
                || q.options[1] != "Falso"
                || indice_respuesta(q).is_none_or(|a| a > 1))
        {
            return Err(DbError::Validacion(format!(
                "Verdadero/Falso inválido en la pregunta {}",
                i + 1
            )));
        }
        if q.tipo == "choice" && indice_respuesta(q).is_none_or(|a| a >= q.options.len()) {
            return Err(DbError::Validacion(format!(
                "Respuesta correcta inválida en la pregunta {}",
                i + 1
            )));
        }
        if q.tipo == "multi"
            && (q.answers.is_empty()
                || q.answers.iter().any(|a| *a >= q.options.len())
                || tiene_duplicados_indices(&q.answers))
        {
            return Err(DbError::Validacion(format!(
                "Selecciona una o más respuestas correctas válidas en la pregunta {}",
                i + 1
            )));
        }
        if q.tipo == "order" && q.items.len() < 2 {
            return Err(DbError::Validacion(format!(
                "Faltan elementos para ordenar en la pregunta {}",
                i + 1
            )));
        }
        if q.tipo == "order" {
            validar_textos(&q.items, i, "elementos")?;
        }
        if q.tipo == "fill" {
            let answer = q.answer.as_str().unwrap_or("").trim();
            if answer.is_empty() {
                return Err(DbError::Validacion(format!(
                    "Falta la respuesta en la pregunta {}",
                    i + 1
                )));
            }
            if q.accepted.iter().any(|v| v.trim().is_empty()) {
                return Err(DbError::Validacion(format!(
                    "Hay respuestas alternativas vacías en la pregunta {}",
                    i + 1
                )));
            }
        }
        if q.tipo == "numeric" {
            let answer = q.answer.as_f64();
            let (Some(answer), Some(min), Some(max)) = (answer, q.min, q.max) else {
                return Err(DbError::Validacion(format!(
                    "Configuración numérica incompleta en la pregunta {}",
                    i + 1
                )));
            };
            let tol = q.tol.unwrap_or(0.0);
            if !answer.is_finite()
                || !min.is_finite()
                || !max.is_finite()
                || !tol.is_finite()
                || min > max
                || answer < min
                || answer > max
                || tol < 0.0
            {
                return Err(DbError::Validacion(format!(
                    "Rango, respuesta o tolerancia inválidos en la pregunta {}",
                    i + 1
                )));
            }
        }
    }
    Ok(())
}

fn indice_respuesta(q: &PreguntaQuiz) -> Option<usize> {
    q.answer.as_u64().and_then(|v| usize::try_from(v).ok())
}

fn validar_textos(items: &[String], pregunta: usize, nombre: &str) -> Result<(), DbError> {
    if items
        .iter()
        .any(|v| v.trim().is_empty() || v.chars().count() > 200)
    {
        return Err(DbError::Validacion(format!(
            "Hay {nombre} vacíos o demasiado largos en la pregunta {}",
            pregunta + 1
        )));
    }
    let normalizados: std::collections::HashSet<String> =
        items.iter().map(|v| v.trim().to_lowercase()).collect();
    if normalizados.len() != items.len() {
        return Err(DbError::Validacion(format!(
            "Hay {nombre} repetidos en la pregunta {}",
            pregunta + 1
        )));
    }
    Ok(())
}

fn tiene_duplicados_indices(items: &[usize]) -> bool {
    let unicos: std::collections::HashSet<usize> = items.iter().copied().collect();
    unicos.len() != items.len()
}
fn map_quiz(r: &rusqlite::Row<'_>) -> rusqlite::Result<Quiz> {
    let raw: String = r.get(4)?;
    let preguntas = serde_json::from_str(&raw).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, Box::new(e))
    })?;
    Ok(Quiz {
        id: r.get(0)?,
        titulo: r.get(1)?,
        descripcion: r.get(2)?,
        tema: r.get(3)?,
        preguntas,
        propietario: r.get(5)?,
        creado_en: r.get(6)?,
        actualizado_en: r.get(7)?,
        intentos_permitidos: r.get(8)?,
        mostrar_respuestas: r.get::<_, i64>(9)? != 0,
    })
}
impl Database {
    pub fn listar_quizzes_estudiante(&self) -> Result<Vec<QuizResumen>, DbError> {
        let c = self.conn()?;
        let mut s = c.prepare(
            "SELECT id,titulo,descripcion,tema,preguntas,actualizado_en,publicado \
             FROM quizzes WHERE publicado=1 ORDER BY actualizado_en DESC,id DESC",
        )?;
        let rows = s.query_map([], |r| {
            let raw: String = r.get(4)?;
            let total_preguntas = serde_json::from_str::<Vec<serde_json::Value>>(&raw)
                .map(|v| v.len())
                .unwrap_or(0);
            Ok(QuizResumen {
                id: r.get(0)?,
                titulo: r.get(1)?,
                descripcion: r.get(2)?,
                tema: r.get(3)?,
                total_preguntas,
                actualizado_en: r.get(5)?,
                publicado: r.get::<_, i64>(6)? != 0,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn obtener_quiz_estudiante(&self, id: i64) -> Result<Quiz, DbError> {
        self.conn()?
            .query_row(
                "SELECT id,titulo,descripcion,tema,preguntas,propietario,creado_en,actualizado_en, \
                 intentos_permitidos,mostrar_respuestas \
                 FROM quizzes WHERE id=?1 AND publicado=1",
                [id],
                map_quiz,
            )
            .optional()?
            .ok_or_else(|| DbError::NoEncontrado("Cuestionario no encontrado".into()))
    }
    /// Lista los cuestionarios que la sesión puede reclamar.
    ///
    /// El filtro no es el `usuario` a secas: lo decide
    /// `propietario_reclamable` (A6), para que el texto `"admin"` de los
    /// cuestionarios heredados no se herede por nombre.
    pub fn listar_quizzes(
        &self,
        usuario: &str,
        rol: Option<&str>,
    ) -> Result<Vec<QuizResumen>, DbError> {
        let Some(dueno) = propietario_reclamable(usuario, rol) else {
            return Ok(Vec::new());
        };
        let c = self.conn()?;
        let mut s = c.prepare("SELECT id,titulo,descripcion,tema,preguntas,actualizado_en,publicado FROM quizzes WHERE propietario=?1 ORDER BY actualizado_en DESC,id DESC")?;
        let rows = s.query_map([dueno], |r| {
            let raw: String = r.get(4)?;
            let n = serde_json::from_str::<Vec<serde_json::Value>>(&raw)
                .map(|v| v.len())
                .unwrap_or(0);
            Ok(QuizResumen {
                id: r.get(0)?,
                titulo: r.get(1)?,
                descripcion: r.get(2)?,
                tema: r.get(3)?,
                total_preguntas: n,
                actualizado_en: r.get(5)?,
                publicado: r.get::<_, i64>(6)? != 0,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }
    /// Un cuestionario, si esta sesión es su dueña.
    ///
    /// La propiedad la decide `propietario_reclamable` (A6): `"admin"` es del
    /// admin del dispositivo, no de cualquier cuenta que se llame así.
    pub fn obtener_quiz(&self, id: i64, usuario: &str, rol: Option<&str>) -> Result<Quiz, DbError> {
        let Some(dueno) = propietario_reclamable(usuario, rol) else {
            return Err(DbError::NoEncontrado("Cuestionario no encontrado".into()));
        };
        self.conn()?.query_row("SELECT id,titulo,descripcion,tema,preguntas,propietario,creado_en,actualizado_en,intentos_permitidos,mostrar_respuestas FROM quizzes WHERE id=?1 AND propietario=?2",params![id,dueno],map_quiz).optional()?.ok_or_else(||DbError::NoEncontrado("Cuestionario no encontrado".into()))
    }
    pub fn publicar_quiz(
        &self,
        id: i64,
        usuario: &str,
        rol: Option<&str>,
        publicado: bool,
    ) -> Result<(), DbError> {
        let Some(dueno) = propietario_reclamable(usuario, rol) else {
            return Err(DbError::NoEncontrado("Cuestionario no encontrado".into()));
        };
        let valor = if publicado { 1 } else { 0 };
        let n = self.conn()?.execute(
            "UPDATE quizzes SET publicado=?1,actualizado_en=CURRENT_TIMESTAMP \
             WHERE id=?2 AND propietario=?3",
            params![valor, id, dueno],
        )?;
        if n == 0 {
            Err(DbError::NoEncontrado("Cuestionario no encontrado".into()))
        } else {
            Ok(())
        }
    }
    /// Crea un cuestionario cuyo propietario es la sesión.
    ///
    /// Una cuenta educativa cuyo `usuario` es el nombre reservado del
    /// administrador no puede ser propietaria (A6): la fila quedaría con el
    /// texto `"admin"` y sería invisible para quien la creó. Se rechaza con un
    /// error de validación en vez de escribir una fila huérfana.
    pub fn crear_quiz(
        &self,
        usuario: &str,
        rol: Option<&str>,
        p: &QuizPayload,
    ) -> Result<Quiz, DbError> {
        validar(p)?;
        let Some(dueno) = propietario_reclamable(usuario, rol) else {
            return Err(DbError::Validacion(MENSAJE_USUARIO_RESERVADO.into()));
        };
        let raw =
            serde_json::to_string(&p.preguntas).map_err(|e| DbError::Validacion(e.to_string()))?;
        let mostrar = if p.mostrar_respuestas { 1 } else { 0 };
        let c = self.conn()?;
        c.execute("INSERT INTO quizzes(titulo,descripcion,tema,preguntas,propietario,intentos_permitidos,mostrar_respuestas) VALUES(?1,?2,?3,?4,?5,?6,?7)",params![p.titulo.trim(),p.descripcion.trim(),p.tema.trim(),raw,dueno,p.intentos_permitidos,mostrar])?;
        self.obtener_quiz(c.last_insert_rowid(), usuario, rol)
    }
    pub fn actualizar_quiz(
        &self,
        id: i64,
        usuario: &str,
        rol: Option<&str>,
        p: &QuizPayload,
    ) -> Result<Quiz, DbError> {
        validar(p)?;
        let Some(dueno) = propietario_reclamable(usuario, rol) else {
            return Err(DbError::NoEncontrado("Cuestionario no encontrado".into()));
        };
        let raw =
            serde_json::to_string(&p.preguntas).map_err(|e| DbError::Validacion(e.to_string()))?;
        let mostrar = if p.mostrar_respuestas { 1 } else { 0 };
        let n=self.conn()?.execute("UPDATE quizzes SET titulo=?1,descripcion=?2,tema=?3,preguntas=?4,intentos_permitidos=?7,mostrar_respuestas=?8,actualizado_en=CURRENT_TIMESTAMP WHERE id=?5 AND propietario=?6",params![p.titulo.trim(),p.descripcion.trim(),p.tema.trim(),raw,id,dueno,p.intentos_permitidos,mostrar])?;
        if n == 0 {
            return Err(DbError::NoEncontrado("Cuestionario no encontrado".into()));
        }
        self.obtener_quiz(id, usuario, rol)
    }
    pub fn eliminar_quiz(&self, id: i64, usuario: &str, rol: Option<&str>) -> Result<(), DbError> {
        let Some(dueno) = propietario_reclamable(usuario, rol) else {
            return Err(DbError::NoEncontrado("Cuestionario no encontrado".into()));
        };
        let n = self.conn()?.execute(
            "DELETE FROM quizzes WHERE id=?1 AND propietario=?2",
            params![id, dueno],
        )?;
        if n == 0 {
            Err(DbError::NoEncontrado("Cuestionario no encontrado".into()))
        } else {
            Ok(())
        }
    }
    pub fn duplicar_quiz(
        &self,
        id: i64,
        usuario: &str,
        rol: Option<&str>,
    ) -> Result<Quiz, DbError> {
        let q = self.obtener_quiz(id, usuario, rol)?;
        self.crear_quiz(
            usuario,
            rol,
            &QuizPayload {
                titulo: format!("{} (copia)", q.titulo),
                descripcion: q.descripcion,
                tema: q.tema,
                preguntas: q.preguntas,
                intentos_permitidos: q.intentos_permitidos,
                mostrar_respuestas: q.mostrar_respuestas,
            },
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn q(t: &str) -> PreguntaQuiz {
        let mut pregunta = PreguntaQuiz {
            tipo: t.into(),
            text: "Pregunta".into(),
            options: vec!["A".into(), "B".into()],
            items: vec!["A".into(), "B".into()],
            answer: serde_json::json!(0),
            answers: vec![],
            time: 20,
            accepted: vec![],
            min: None,
            max: None,
            tol: None,
        };
        match t {
            "truefalse" => pregunta.options = vec!["Verdadero".into(), "Falso".into()],
            "multi" => pregunta.answers = vec![0],
            "fill" => pregunta.answer = serde_json::json!("respuesta"),
            "numeric" => {
                pregunta.answer = serde_json::json!(5);
                pregunta.min = Some(0.0);
                pregunta.max = Some(10.0);
                pregunta.tol = Some(0.0);
            }
            _ => {}
        }
        pregunta
    }
    #[test]
    fn seis_tipos() {
        for t in TIPOS {
            assert!(validar(&QuizPayload {
                titulo: "Quiz".into(),
                descripcion: "".into(),
                tema: "General".into(),
                preguntas: vec![q(t)],
                intentos_permitidos: None,
                mostrar_respuestas: false
            })
            .is_ok())
        }
    }
    #[test]
    fn tipo_invalido() {
        assert!(validar(&QuizPayload {
            titulo: "Quiz".into(),
            descripcion: "".into(),
            tema: "General".into(),
            preguntas: vec![q("hack")],
            intentos_permitidos: None,
            mostrar_respuestas: false
        })
        .is_err())
    }

    fn payload(q: PreguntaQuiz) -> QuizPayload {
        QuizPayload {
            titulo: "Quiz".into(),
            descripcion: "".into(),
            tema: "General".into(),
            preguntas: vec![q],
            intentos_permitidos: None,
            mostrar_respuestas: false,
        }
    }

    #[test]
    fn intentos_permitidos_acepta_de_uno_a_cien_y_rechaza_el_resto() {
        // S17: el techo es `None` (los que el alumno quiera) o un entero entre 1
        // y 100. 0, negativo o mas de 100 no significan nada y son rechazo.
        let mut p = payload(q("choice"));
        for valido in [None, Some(1), Some(100)] {
            p.intentos_permitidos = valido;
            assert!(validar(&p).is_ok(), "{valido:?} deberia aceptarse");
        }
        for invalido in [Some(0), Some(-1), Some(101)] {
            p.intentos_permitidos = invalido;
            let err = validar(&p).expect_err(&format!("{invalido:?} deberia rechazarse"));
            let mensaje = err.to_string();
            assert!(
                mensaje.contains("intentos"),
                "el mensaje es en espanol y habla de intentos: {mensaje}"
            );
        }
    }

    #[test]
    fn seleccion_multiple_exige_respuesta() {
        let mut pregunta = q("multi");
        pregunta.answers.clear();
        assert!(validar(&payload(pregunta.clone())).is_err());
        pregunta.answers = vec![0, 1];
        assert!(validar(&payload(pregunta)).is_ok());
    }

    #[test]
    fn seleccion_unica_exige_indice_valido() {
        let mut pregunta = q("choice");
        pregunta.answer = serde_json::json!(9);
        assert!(validar(&payload(pregunta)).is_err());
    }

    #[test]
    fn verdadero_falso_es_fijo() {
        let mut pregunta = q("truefalse");
        pregunta.options = vec!["Sí".into(), "No".into()];
        assert!(validar(&payload(pregunta)).is_err());
    }

    #[test]
    fn rechaza_opciones_vacias_o_repetidas() {
        let mut vacia = q("choice");
        vacia.options[1] = " ".into();
        assert!(validar(&payload(vacia)).is_err());
        let mut repetida = q("choice");
        repetida.options = vec!["A".into(), " a ".into()];
        assert!(validar(&payload(repetida)).is_err());
    }

    #[test]
    fn completar_exige_respuesta() {
        let mut pregunta = q("fill");
        pregunta.answer = serde_json::json!("");
        assert!(validar(&payload(pregunta)).is_err());
    }

    #[test]
    fn numerica_valida_rango_y_tolerancia() {
        let mut pregunta = q("numeric");
        pregunta.answer = serde_json::json!(7);
        pregunta.min = Some(1.0);
        pregunta.max = Some(10.0);
        pregunta.tol = Some(0.5);
        assert!(validar(&payload(pregunta.clone())).is_ok());
        pregunta.tol = Some(-1.0);
        assert!(validar(&payload(pregunta)).is_err());
    }

    #[test]
    fn vista_estudiante_no_expone_soluciones() {
        let quiz = Quiz {
            id: 1,
            titulo: "Demo".into(),
            descripcion: "".into(),
            tema: "General".into(),
            preguntas: vec![q("choice")],
            propietario: "admin".into(),
            creado_en: "".into(),
            actualizado_en: "".into(),
            intentos_permitidos: None,
            mostrar_respuestas: false,
        };
        let json = serde_json::to_value(quiz.para_estudiante()).unwrap();
        let pregunta = &json["preguntas"][0];
        assert!(pregunta.get("answer").is_none());
        assert!(pregunta.get("answers").is_none());
        assert!(pregunta.get("accepted").is_none());
        assert!(pregunta.get("tol").is_none());
    }

    #[test]
    fn servidor_califica_los_seis_tipos() {
        let preguntas = TIPOS.iter().map(|t| q(t)).collect::<Vec<_>>();
        let quiz = Quiz {
            id: 1,
            titulo: "Demo".into(),
            descripcion: "".into(),
            tema: "General".into(),
            preguntas,
            propietario: "admin".into(),
            creado_en: "".into(),
            actualizado_en: "".into(),
            intentos_permitidos: None,
            mostrar_respuestas: true,
        };
        let entrega = EntregaQuiz {
            respuestas: vec![
                serde_json::json!(0),
                serde_json::json!(0),
                serde_json::json!([0]),
                serde_json::json!(["A", "B"]),
                serde_json::json!(5),
                serde_json::json!("respuesta"),
            ],
        };
        let resultado = quiz.calificar(&entrega);
        assert_eq!(resultado.correctas, 6);
        assert_eq!(resultado.porcentaje, 100);
    }
}
