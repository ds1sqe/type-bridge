# Abstract types

Abstract entities, relations, and attributes are declared in Split-YAML with
`abstract: true`. They define shared schema and polymorphic query boundaries but
are not concrete values to insert.

```yaml
attributes:
  identifier:
    abstract: true
    value: string
  employee-id:
    sub: identifier

entities:
  party:
    abstract: true
    owns:
      employee-id: {key: true}
  person:
    sub: party
  company:
    sub: party

relations:
  participation:
    abstract: true
    relates: [participant]
  employment:
    sub: participation
    relates:
      employee: {as: participant}

plays:
  party:
    participation: [participant]
  person:
    employment: [employee]
```

Generation emits type-safe tokens for abstract query roots and constructors only
for valid concrete model forms.

## Exact versus subtype queries

```python
from app_models import Party, Person

people = db.read(Person.exact())
parties = db.read(Party.all())
```

`Party.all()` includes concrete descendants and hydrates each as its generated
class. Use `Person.exact()` for instances of just that concrete type.

In TypeScript, `Party.all()` and `Party.where(...)` match concrete descendants.

Inherited ownership and roles are resolved by the Rust schema engine before
projection. Generated code does not recompute a hierarchy by inspecting target-
language inheritance.
