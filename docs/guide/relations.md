# Relations

Relations are generated from Split-YAML `relations` and `plays` facts. Each
generated role token preserves both its declaring relation and permitted player
types.

## Declare roles and players

```yaml
attributes:
  person-id: {value: string}
  company-id: {value: string}
  since: {value: date}

entities:
  person:
    owns: {person-id: {key: true}}
  company:
    owns: {company-id: {key: true}}

relations:
  employment:
    owns:
      since: {card: {min: 0, max: 1}}
    relates:
      employee: {card: 1}
      employer: {card: 1}

plays:
  person:
    employment:
      employee: {card: {min: 0, max: 1}}
  company:
    employment: [employer]
```

Relates-side cardinality constrains players on one relation instance. Plays-side
cardinality constrains how often a player participates in that role.
Python generation requires each role to admit at least one player type. If
generation names an unplayed role, declare a `plays` fact for a player type.

An unordered role is a set: a repeated player counts once toward its
relates-side cardinality. Insert, put, batch put, and update normalize equivalent
player references before checking that cardinality. Model normalization keeps
positions and repetitions in ordered roles; `distinct: true` rejects repetitions.
Supported TypeDB providers currently refuse writes with populated ordered roles.

## Construct and write a generated relation

```python
from datetime import date
from app_models import Company, Employment, Person, select

db.write(Person.put(person_id="ada"))
db.write(Company.put(company_id="acme"))
ada = Person.get("ada")
(job,) = db.write(Employment.insert(employee=ada, employer=Company.get("acme"),
                                    since=date(2026, 1, 1)))
```

The employee and employer bindings identify the stored players. A role
accepts the player types declared by its `plays` facts. A relation with
no player is a value too, where every role admits none: its insert
answers its row, as TypeDB's does, and TypeDB drops the relation at
commit.

## Query through roles

```python
people = Person.all()
jobs = Employment.where(Employment.employee == people)
rows = db.read(select(people, jobs))
```

## Relation inheritance and specialization

```yaml
relations:
  participation:
    abstract: true
    relates: [participant]
  employment:
    sub: participation
    relates:
      employee: {as: participant, card: 1}
```

`as` specializes a parent role. Generated constructors expose the effective
child role, while exact/subtype queries preserve the canonical declaring-role
identity required by TypeDB. Specialization is supported in the first
migration and when adding new relation types. Changing specialization on an
existing relation uses a no-instances assertion, including its subtypes;
populated relations require an explicit data migration before that change.
A specializing role must satisfy both its local cardinality (including the
default) and the parent's cardinality. Generated create inputs use their
intersection, so an inherited minimum of one makes the specializing player
required even when the child omits `card`.


Ordered/list roles are declared with the Split-YAML ordering facts supported by
the selected semantic profile. Provider capability checks remain authoritative;
generation never claims an operation the provider runtime cannot execute.
