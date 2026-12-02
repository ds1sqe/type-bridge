use serde::Serialize;

/// Logical model identities use keys except for notes, which may have the
/// same amount. Keep each note occurrence in state and in the answer.
#[derive(Clone, Debug, Serialize, Ord, PartialOrd, Eq, PartialEq)]
pub enum Model {
    Item {
        id: i64,
        price: Option<i64>,
        stock: Option<i64>,
        tags: Vec<i64>,
    },
    Buyer {
        id: i64,
        balance: i64,
        stock: Option<i64>,
    },
    Note(i64),
    NamedNote(String, i64),
    Sale {
        ticket: i64,
        buyer: i64,
        goods: Vec<i64>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum Answer {
    Models(Vec<Vec<(Model, bool)>>),
    RepeatedModels(Vec<Vec<(Model, bool)>>, usize),
    ModelValues(Vec<((Model, bool), Option<i64>)>),
    Count(usize),
    Reduce(i64),
    AggregateRows(Vec<Vec<Option<i64>>>),
    Exists(bool),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Observation {
    pub state: Vec<Model>,
    pub removed_from_seed: Vec<Model>,
    pub answer: Result<Answer, String>,
    pub committed: bool,
}

pub fn seed() -> Vec<Model> {
    let mut rows = vec![Model::Note(200), Model::NamedNote("alpha".into(), 70)];
    for id in 1..=2 {
        rows.push(Model::Item {
            id,
            price: Some(4),
            stock: Some(10 * id),
            tags: if id == 1 { vec![6, 7] } else { vec![8] },
        });
        rows.push(Model::Buyer {
            id,
            balance: 100 * id,
            stock: (id == 1).then_some(9),
        });
    }
    rows.push(Model::Item {
        id: 3,
        price: None,
        stock: None,
        tags: vec![],
    });
    // Every link stage gets its own empty role, unlink removes a seeded role.
    for ticket in 0..=3 {
        rows.push(Model::Sale {
            ticket,
            buyer: 1,
            goods: if ticket == 0 { vec![1, 2] } else { vec![] },
        });
    }
    rows.sort();
    rows
}
