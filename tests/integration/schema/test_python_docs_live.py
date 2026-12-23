"""Run the published Python examples in order against their generated packages."""

from __future__ import annotations

import asyncio
import importlib
import logging
import multiprocessing
import shutil
import subprocess
import sys
from collections.abc import Callable, Iterator
from contextlib import ExitStack, closing
from functools import cache
from pathlib import Path
from types import ModuleType
from typing import Any

import pytest

from scripts.ci.check_upgrade_guide import ROOT, fenced_blocks, python_task_examples
from tests.integration.schema.test_generated_projection_live import (
    ACCEPTANCE_DIRECTORY,
    CORE,
    _generated_proxy_server,
)
from type_bridge import Database
from type_bridge._native import core_database_for
from type_bridge.steps import StepConnection

pytestmark = pytest.mark.integration
EXAMPLES = python_task_examples()
QUICKSTART = ROOT / "docs/getting-started/quickstart.md"
SHOP_SCHEMA = ROOT / "tests/contracts/sdk_conformance/writes/shop/schema"
SHOP_MANIFEST = ROOT / "examples/shop/python/typebridge.example.yaml"


def _schema(page: Path) -> tuple[str, Path]:
    if page == Path("README.md"):
        return "shop", SHOP_MANIFEST
    if page.name == "shop-queries.md":
        return "shop_models", SHOP_SCHEMA.parent.parent / "scenarios/schema/fragments/shelf.yaml"
    if page.name == "worked-examples.md":
        return "shop", SHOP_SCHEMA / "fragments/shop.yaml"
    if page.name in ("models.md", "checkout.md", "concurrency.md"):
        return "shop", ACCEPTANCE_DIRECTORY / "schema-python-step-shop.yaml"
    if page.name == "upgrade-3.0.md":
        return "sales", ACCEPTANCE_DIRECTORY / "schema-python-step-inheritance.yaml"
    if page.name == "typed-queries.md":
        return "app_models", ACCEPTANCE_DIRECTORY / "schema-rust-guide.yaml"
    if page.name == "migrations.md":
        return "app_models", CORE / "crates/cli/tests/migration_user_steps_live/person.yaml"
    if page.name in (
        "SKILL.md",
        "attributes.md",
        "entities.md",
        "relations.md",
        "abstract-types.md",
    ):
        return "app_models", ROOT / page
    return "app_models", QUICKSTART


def _prepare_workspace(ws: Path, package: str, source: Path) -> None:
    if source == SHOP_MANIFEST:
        shutil.copytree(SHOP_SCHEMA, ws / "schema")
        shutil.copy(source, ws / "typebridge.yaml")
        return

    fragments = ws / "schema"
    fragments.mkdir()
    schema = source.read_text()
    if source.suffix == ".md":
        schema = next(s for s in fenced_blocks(source, "yaml") if "attributes:" in s)
        if not schema.startswith("format:"):
            schema = "format: typebridge.schema/v2\n" + schema
    (fragments / "application.yaml").write_text(schema)
    if source.name == "shop.yaml":
        shutil.copy(ROOT / "examples/walkthrough/documents.yaml", fragments)
    (ws / "schema.yaml").write_text("format: typebridge.schema-set/v1\nsources: [schema/*.yaml]\n")
    (ws / "typebridge.yaml").write_text(
        "format: typebridge.workspace/v1\nschema:\n  root: schema.yaml\n  ownership: exclusive\n"
        "  managed-scope: docs\ncompatibility:\n  semantic-profile: typedb-3.13.6/v1\n"
        f"migrations:\n  app-label: docs\nbindings:\n  python: {{output: {package}}}\n"
    )


@pytest.fixture(scope="module")
def generate(tmp_path_factory: pytest.TempPathFactory) -> Callable[[str, Path], Path]:
    @cache
    def build(package: str, source: Path) -> Path:
        ws = tmp_path_factory.mktemp("docs-package")
        _prepare_workspace(ws, package, source)
        cli = [
            "cargo",
            "run",
            "--quiet",
            "--locked",
            "--manifest-path",
            str(CORE / "crates/cli/Cargo.toml"),
            "--",
        ]
        if not source.with_suffix(".tql").is_file():
            subprocess.run([*cli, "migration", "make", "--name", "initial"], cwd=ws, check=True)
        if source.name == "person.yaml":
            shutil.copy(source.with_name("gender.data.yaml"), ws / "migrations")
            subprocess.run(
                [*cli, "migration", "make", "--name", "gender", "--data-step", "gender.data.yaml"],
                cwd=ws,
                check=True,
            )
        subprocess.run([*cli, "schema", "generate"], cwd=ws, check=True)
        return ws

    return build


def _seed(page: str, m: ModuleType, db: Any) -> None:
    if page in ("models.md", "worked-examples.md"):
        db.write(m.Item.insert(sku="I1", price=3, stock=5))
        db.write(m.Account.insert(account_id="A1", balance=10))
        if page == "models.md":
            db.write(m.Item.insert(sku="ABC", stock=4))
        else:
            for model in (m.Report, m.Memo):
                db.write(model.insert(doc_id=model.__name__, status="archived"))
    elif page == "concurrency.md":
        db.write(m.Item.insert(sku="I1", stock=1, price=3))
    elif page == "checkout.md":
        db.write(m.Item.insert(sku="pen", stock=4, price=3))
        db.write(m.Item.insert(sku="book", stock=1, price=40))
        db.write(m.Account.insert(account_id="A1", balance=100))
    elif page == "abstract-types.md":
        db.write(m.Person.insert(employee_id="A"))
        db.write(m.Company.insert(employee_id="B"))
    elif page == "upgrade-3.0.md":
        for code in ("A", "B"):
            db.write(m.Employee.insert(code=code))
        db.write(m.SpecialDeal.insert(seller=m.Employee.get("B"), n=4))
    elif page == "typed-queries.md":
        db.write(m.Person.insert(name="Ada", person_id="p2", age=36, score=42))
        db.write(m.Person.insert(name="Ben", person_id="p1"))
        db.write(m.Person.insert(name="Kim", person_id="p3", age=16))
        db.write(m.Employment.insert(employee=m.Person.get("Ada")))
    elif page == "queries.md":
        db.write(m.Person.insert(person_id="ada", age=36))
        db.write(m.Company.insert(company_id="acme"))
        db.write(m.Employment.insert(employee=m.Person.get("ada"), employer=m.Company.get("acme")))
    elif page == "migrations.md":
        for ssn in ("1231", "1232"):
            db.write(m.Person.insert(ssn=ssn))


@pytest.fixture
def documented_models(
    page: Path, generate: Callable[[str, Path], Path], monkeypatch: pytest.MonkeyPatch
) -> Iterator[ModuleType]:
    package, source = _schema(page)
    monkeypatch.syspath_prepend(str(generate(package, source)))
    try:
        yield importlib.import_module(package)
    finally:
        for key in tuple(sys.modules):
            if key == package or key.startswith(package + "."):
                del sys.modules[key]


def _run_examples(page: Path, db: Any, direct: Database) -> dict[str, Any]:
    scope: dict[str, Any] = {"__name__": "__main__", "db": db, "direct": direct}
    for i, block in enumerate(EXAMPLES[page], 1):
        exec(compile(block, f"{page} (Python block {i})", "exec", dont_inherit=True), scope)
    return scope


def _check_readme_checkout(
    checkout: Callable[[StepConnection], int],
    m: ModuleType,
    client: StepConnection,
    direct: Database,
) -> None:
    # Read the committed state independently, including after each rejected cart.
    def check_state(balance: int, pens: int, books: int, *, bought: bool = False) -> None:
        assert direct.read(m.Account.get("A1").one()).balance.value == balance
        assert direct.read(m.Item.get("pen").one()).stock.value == pens
        assert direct.read(m.Item.get("book").one()).stock.value == books
        lines = direct.read(m.OrderLine.all())
        assert sorted(
            (
                line.order_id.value,
                line.buyer.account_id.value,
                line.item.sku.value,
                line.quantity.value,
            )
            for line in lines
        ) == ([("O1", "A1", "book", 1), ("O1", "A1", "pen", 2)] if bought else [])

    client.write(m.Account.insert(account_id="A1", balance=100))
    client.write(m.Item.insert(sku="pen", price=3, stock=1))
    client.write(m.Item.insert(sku="book", price=40, stock=1))
    assert checkout(client) == 0
    check_state(100, 1, 1)

    client.write(m.Item.get("pen").set(stock=10))
    client.write(m.Item.get("book").set(stock=0))
    assert checkout(client) == 0
    check_state(100, 10, 0)

    client.write(m.Item.get("book").set(stock=1))
    client.write(m.Account.get("A1").set(balance=45))
    assert checkout(client) == 0
    check_state(45, 10, 1)

    client.write(m.Account.get("A1").set(balance=100))
    assert checkout(client) == 1
    check_state(54, 8, 0, bought=True)
    assert checkout(client) == 0
    check_state(54, 8, 0, bought=True)


def _check_debugging_examples(page: Path, policy: object, endpoint: str | None) -> None:
    m = importlib.import_module("app_models")
    with closing(m.connect(policy)) as direct:
        scope = _run_examples(page, m.connect_proxy(endpoint) if endpoint else direct, direct)
        assert scope["statements"]


@pytest.mark.parametrize("page", EXAMPLES, ids=str)
@pytest.mark.parametrize("route", ["direct", "proxy"])
def test_python_task_examples_live(
    page: Path,
    route: str,
    documented_models: ModuleType,
    db: Database,
    tmp_path: Path,
    capsys: pytest.CaptureFixture[str],
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    m = documented_models
    _, source = _schema(page)
    name = db.database_name + "_docs"
    policy = m.DirectConnectionPolicy(
        endpoint=db.address,
        database=name,
        username=db.username,
        password=db.password,
        http_port=db.http_port,
    )
    direct = m.connect(policy)
    native = core_database_for(direct)
    databases = db.driver.databases
    assert native.inspect_database_pair() == "absent"
    try:
        direct.create_database()
        ddl = source.with_suffix(".tql")
        if ddl.is_file():
            direct.execute_query(ddl.read_text(), transaction_type="schema")
        else:
            catalog = m.open_migration_catalog()
            first = catalog.entry(0).id
            preview = catalog.preview_apply([], [first])
            preview.authorize(preview.approval_builder().finish()).execute(native, "schema")
        with ExitStack() as stack:
            for namespace in ("type_bridge", "type_bridge.io"):
                logger = logging.getLogger(namespace)
                stack.callback(logger.setLevel, logger.level)
            endpoint = None
            if route == "proxy":
                endpoint = stack.enter_context(
                    _generated_proxy_server(direct, m, tmp_path, tmp_path / "requests.jsonl")
                )
            if page.name == "debugging.md":
                # The native tracing subscriber reads RUST_LOG when Python imports it.
                monkeypatch.setenv("RUST_LOG", "type_bridge=trace")
                process = multiprocessing.get_context("spawn").Process(
                    target=_check_debugging_examples, args=(page, policy, endpoint)
                )
                process.start()
                process.join()
                assert process.exitcode == 0
                return
            client = m.connect_proxy(endpoint) if endpoint else direct
            _seed(page.name, m, client)
            if page.name == "typedb.md":
                monkeypatch.setenv("TYPEDB_ADDRESS", db.address)
                monkeypatch.setenv("TYPEDB_DATABASE", name)
                monkeypatch.setenv("TYPEDB_HTTP_PORT", str(db.http_port))
                monkeypatch.setenv("TYPEDB_VERSION", direct.detected_server_version())
            scope = _run_examples(page, client, direct)
            if page == Path("README.md"):
                _check_readme_checkout(scope["checkout"], m, client, direct)
            elif page == Path("docs/guide/upgrade-3.0.md"):
                assert capsys.readouterr().out.splitlines()[-3:] == ["A 0", "B 1", "2"]
            elif page.name in ("queries.md", "quickstart.md", "relations.md"):
                assert len(scope["rows"]) == 1
            elif page.name == "typed-queries.md":
                scores = [score for (score,) in scope["rows"]]
                assert [s.value for s in scores if s is not None] == [42]
                assert sum(s is None for s in scores) == 2
                assert sorted(p.person_id.value for p in scope["included"]) == ["p1", "p2"]
                assert sorted(p.person_id.value for p in scope["remaining"]) == ["p1", "p3"]
            elif page.name == "abstract-types.md":
                assert [type(p) for p in scope["people"]] == [m.Person]
                assert {type(p) for p in scope["parties"]} == {m.Person, m.Company}
            elif page.name == "shop-queries.md":
                dearer = scope["dearer"]
                pairs = m.plan(dearer, m.select(dearer))
                unique = pairs.distinct()
                assert sorted(d.sku.value for (d,) in client.read(unique)) == ["coke", "iced-tea"]
                assert sorted(d.sku.value for (d,) in client.read(pairs)) == [
                    "coke",
                    "coke",
                    "iced-tea",
                ]
                shelves = scope["shelves"]
                assert list(shelves) == ["b-bay", "night-owl"]
                book, drink, missing = [row[1] for row in scope["rows"]]
                assert isinstance(book, m.Book) and book.author.value == "Noor Vale"
                assert isinstance(drink, m.Drink) and drink.volume.value == 330
                assert missing is None
                night = m.Store.get("night-owl")
                listings = client.read(m.Listing.where(m.Listing.seller == night))
                assert {line.iid for line in scope["listings"]} == {line.iid for line in listings}
                assert sorted(line.product.sku.value for line in listings) == ["coke", "iced-tea"]
                assert [line.stock.value for line in listings] == [0, 0]
            elif page.name == "checkout.md":
                assert scope["completed"]
                assert client.read(m.Account.get("A1").one()).balance.value == 54
                assert client.read(m.Item.get("pen").one()).stock.value == 2
                assert client.read(m.Item.get("book").one()).stock.value == 0
                assert client.write(scope["checkout"]) is None
                assert client.read(m.Item.get("pen").one()).stock.value == 2
                assert client.read(m.Account.get("A1").one()).balance.value == 54
                assert client.read(m.OrderLine.all().count()) == 2
            elif page.name == "concurrency.md":
                assert scope["reserved"][0].stock.value == 0
            elif page.name == "models.md":

                async def check_inventory() -> None:
                    adb = (
                        await m.connect_proxy_async(endpoint)
                        if endpoint
                        else await m.connect_async(policy)
                    )
                    try:
                        item, size = await scope["read_inventory"](adb)
                        assert item.stock.value == 5 and size == 2
                    finally:
                        await adb.close()

                asyncio.run(check_inventory())
            elif page.name == "migrations.md":
                catalog = scope["catalog"]
                first, second = (catalog.entry(i).id for i in range(2))
                apply = catalog.preview_apply([first], [second])
                approvals = apply.approval_builder()
                approvals.approve(0)
                apply.authorize(approvals.finish()).execute(native, "forward")
                assert [p.gender.value for p in client.read(m.Person.all().sort(m.Person.ssn))] == [
                    "male",
                    "female",
                ]
                rollback = catalog.preview_rollback([first, second], [second])
                approvals = rollback.approval_builder()
                approvals.approve(0)
                rollback.authorize(approvals.finish()).execute(native, "reverse")
                assert all(p.gender is None for p in client.read(m.Person.all()))
    finally:
        direct.close()
        for owned in (name + "__tb_journal", name):
            if databases.contains(owned):
                databases.get(owned).delete()
