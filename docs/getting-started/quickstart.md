# Python quick start

TypeBridge applications define their schema in Split-YAML and import generated
Python models for typed reads and writes.

TypeBridge 3.0 supports only TypeDB 3.16, starting with `3.16.0-rc0`.
Older servers are unsupported and refused at connect.

Install the 3.0 preview in a virtual environment with
`pip install "type-bridge==3.0.0rc0"` ([other ways](installation.md)). It
brings the `type-bridge` command. Keep the environment active and work in an
empty directory.

## 1. Create the workspace

Create `typebridge.yaml`:

```yaml
format: typebridge.workspace/v1

schema:
  root: schema/schema.yaml
  ownership: exclusive
  managed-scope: quickstart

compatibility:
  semantic-profile: typedb-3.13.6/v1

migrations:
  directory: migrations
  app-label: quickstart
  destructive: require-approval

bindings:
  python:
    output: app_models

environments:
  development:
    database: quickstart
    uri: localhost:1729
    tls: 'false'
    migrate: 'true'
    credential:
      username: env:TYPEDB_USERNAME
      password: env:TYPEDB_PASSWORD
```

Create `schema/schema.yaml`:

```yaml
format: typebridge.schema-set/v1
sources: [application.yaml]
```

Create `schema/application.yaml`:

```yaml
format: typebridge.schema/v2

attributes:
  person-id: {value: string}
  age: {value: integer}
  company-id: {value: string}

entities:
  person:
    owns:
      person-id: {key: true}
      age: {card: {min: 0, max: 1}}
  company:
    owns:
      company-id: {key: true}

relations:
  employment:
    relates:
      employee: {card: 1}
      employer: {card: 1}

plays:
  person:
    employment: [employee]
  company:
    employment: [employer]
```

## 2. Check, migrate, and generate

```bash
export TYPEDB_USERNAME=admin
export TYPEDB_PASSWORD=password
type-bridge --manifest typebridge.yaml schema check
type-bridge --manifest typebridge.yaml schema generate
type-bridge --manifest typebridge.yaml migration make --name initial
type-bridge --manifest typebridge.yaml migration apply --environment development
```

`schema check` is offline. Migration application is the explicit database
change; generation never mutates TypeDB. The generated Python package privately
embeds the verified authority used by its generated steps, so this
ordinary application path does not configure, generate, or read an external
JSON authority. Commit the workspace and migration history, and regenerate all
outputs after an accepted schema change.

## 3. Put and filter one type

Import the package as `import app_models as app`. For the local workspace, set
`policy = app.DirectConnectionPolicy("localhost:1729", "quickstart",
username="admin", password="password")` and open `db = app.connect(policy)`.
Use the connection to put a person by key and read back the adults.

```python
from app_models import Person

(ada,) = db.write(Person.put(person_id="ada", age=36))
adults = db.read(Person.where(Person.age >= 18))
for adult in adults:
    print(adult.person_id.value)
```

## 4. Insert a relation

Bind its players by their keys. A relation write returns the matching rows.

```python
from app_models import Company, Employment

db.write(Company.put(company_id="acme"))
(job,) = db.write(Employment.insert(employee=Person.get("ada"), employer=Company.get("acme")))
```

## 5. Query across types

Select the same person binding used by the employee role predicate. Each row
pairs an adult with their employment.

```python
from app_models import select

people = Person.where(Person.age >= 18)
jobs = Employment.where(Employment.employee == people)
rows = db.read(select(people, jobs))
```

## Next steps

- [Model TypeDB data](../guide/models.md)
- [CRUD and transactions](../guide/crud.md)
- [Immutable generated queries](../guide/typed-queries.md)
- [Split-YAML reference](../guide/split-yaml-v1.md)
- [Schema and migration workflows](../guide/schema-workflows.md)
