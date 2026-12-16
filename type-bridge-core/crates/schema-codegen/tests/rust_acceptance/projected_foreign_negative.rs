fn construction(reference: foreign::PersonRef) {
    let _ = generated::PlainActivity::new(reference);
}

fn hydration(person: foreign::Person) -> generated::Person {
    person
}

fn main() {}
