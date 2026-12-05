# Entities

Declare entity types, ownership, and inheritance in Split-YAML. Generation
produces exact application classes and query tokens for each target language.

## Declare an entity

```yaml
format: typebridge.schema/v2
attributes:
  person-id: {value: string}
  name: {value: string}
  age: {value: integer}
  aliases: {value: string}

entities:
  person:
    doc: A person in the application domain.
    owns:
      person-id: {key: true}
      name: {card: 1}
      age: {card: {min: 0, max: 1}}
      aliases: {card: {min: 0, max: 3}}
```

`key: true` identifies the idempotent `put` key. An exact `card: 1` field is
required, `0..1` is optional, and a maximum above one generates a collection.

## Construct generated entities

=== "Python"

    ```python
    from app_models import Age, Name, Person, PersonId

    ada = Person(
        person_id=PersonId("ada"),
        name=Name("Ada"),
        age=Age(36),
    )
    ```

=== "TypeScript"

    ```ts
    // A model is a value that builds plans; the insert answers a list of its rows.
    const ada = await db.write(Person.insert({ personId: "ada", name_: "Ada", age: 36n }).one()); // Person
    ```

=== "Rust"

    ```rust
    let insert = Person::insert().person_id("ada").name("Ada").age(36);
    ```

Target-language names are generated deterministically from schema labels. The
canonical TypeDB label remains embedded in the verified projection.

## Inheritance and abstract entities

```yaml
entities:
  party:
    abstract: true
    owns:
      party-id: {key: true}
  person:
    sub: party
    owns:
      age: {card: {min: 0, max: 1}}
  employee:
    sub:
      type: person
      doc: A working person.
    owns:
      rank: {card: 1}
```

In Python, `Person.exact()` scans only the concrete type. `Party.all()`
also matches descendants. Each result has its stored concrete type.

In TypeScript, `Party.all()` and `Party.where(...)` read the hierarchy.

## CRUD

Write a person using its key and required fields, then read it back:

```python
stored = db.write(Person.put(person_id="ada", name="Ada", age=36).one())
found = db.read(Person.get("ada").one())
assert found.iid == stored.iid
```

See [CRUD and transactions](crud.md) for filters, batch writes and deletes.
