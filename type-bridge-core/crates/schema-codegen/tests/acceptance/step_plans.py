"""Projection columns, terminal result types and read/write composition."""

import asyncio
from collections.abc import Hashable
from datetime import timedelta
from typing import assert_type

from input_models.models import (
    Day,
    DirectConnectionPolicy,
    Item,
    Purchase,
    Sample,
    Sku,
    Span,
    Stock,
    Tagged,
    Tags,
    collect,
    connect_async,
    connect_proxy_async,
    count,
    cross,
    max_,
    mean,
    median,
    optional,
    plan,
    select,
    std,
    sum_,
)
from pydantic import TypeAdapter
from rv import Code, Employee, Meeting, N, Person, SpecialDeal, Webinar
from type_bridge_core import QueryCancellation, QueryExecutionResourceLimits

from type_bridge import ExecutionProgramExplanation, Iid
from type_bridge.model_values import Decimal, Double, Integer, Many, RequiredMany
from type_bridge.steps import AsyncStepConnection, SortKey, Staged, StepConnection

type _OptionalRow = tuple[Item, Purchase, Sku | None, Stock | None, Purchase | None]


def result_types(db: StepConnection) -> None:
    with db.write() as tx:
        inserted = tx.stage(Item.insert(sku="new", stock=1))
        assert_type(inserted, Staged[list[Item]])
    assert_type(inserted.result(), list[Item])
    with db.read() as tx_read:
        found = tx_read.stage(Item.get("new"))
    assert_type(found.result(), list[Item])
    i = Item.all()
    p = Purchase.where(Purchase.product == i)
    a = Item.get("A")
    assert_type(a.iid, Iid)
    iid = Iid("0x1e00000000000000000000")
    assert_type(db.read(Item.where(Item.iid == iid).first()), Item | None)
    assert_type(db.read(Meeting.where(Meeting.zoned == "2026-01-01T00:00:00Z")), list[Meeting])
    assert_type(db.read(Employee.get("E")), list[Employee])
    assert_type(db.read(Person.get_exact("P")), list[Person])
    assert_type(db.read(Employee.get_exact("E").one()), Employee)
    people = Person.all()
    assert_type(db.read(people.where(people.is_(Employee))), list[Person])
    assert_type(db.read(people.where(people.is_exact(Person))), list[Person])
    assert_type(db.write(Person.put(code="P")), list[Person])
    assert_type(db.write(Person.put_exact(code="P")), list[Person])
    assert_type(db.write(Employee.put_exact(code="E").one()), Employee)
    assert_type(db.read(i.one()).iid, Iid | None)
    assert_type(db.read(select(a.iid)), list[tuple[Iid]])
    assert_type(db.read(i.group_by(i.iid).reduce(count())), list[tuple[Iid, tuple[int]]])
    assert_type(db.read(i.group_by(5).reduce(count())), list[tuple[int, tuple[int]]])
    assert_type(db.read(i.group_by("any").reduce(count(i.sku))), list[tuple[str, tuple[int]]])
    assert_type(db.read(i.group_by(True).reduce(count(i.iid))), list[tuple[bool, tuple[int]]])
    assert_type(db.read(i.reduce(count(), count(i.tags))), tuple[int, int])
    assert_type(
        db.read(i.group_by(5, i.sku, i.stock).reduce(count(), count(i.tags))),
        list[tuple[tuple[int, Sku, Stock], tuple[int, int]]],
    )
    i.sort(i.iid.desc())
    assert_type(Item.tags, Many[Tags])
    assert_type(a.tags, Many[Tags])
    assert_type(i.tags, Many[Tags])
    assert_type(db.read(i.one()).tags, list[Tags])
    assert_type(db.read(select(a.tags)), list[tuple[Tags | None]])
    assert_type(db.read(select(i, i.tags, i.sku)), list[tuple[Item, Tags | None, Sku]])
    assert_type(db.read(select(i.tags.length())), list[tuple[Integer | None]])
    t = Tagged.all()
    assert_type(t.tags, RequiredMany[Tags])
    assert_type(db.read(select(t.tags)), list[tuple[Tags]])
    assert_type(db.read(select(t.tags.length())), list[tuple[Integer]])
    keys: set[Hashable] = {Stock(3), Sku("I1"), Day("2024-01-01")}
    assert_type(keys, set[Hashable])
    assert_type(dict(db.read(i.group_by(i.stock).reduce(count()))), dict[Stock, tuple[int]])
    literal = Item.insert(sku="B", stock=4)
    names: list[str] = ["red"]
    Item.insert(sku="T", stock=1, tags=names)
    write = i.set(stock=1)
    explanation = i.explain()
    assert_type(explanation, ExecutionProgramExplanation)
    for stage in explanation.steps:
        if stage["kind"] == "bound":
            assert_type(stage["plan"]["statements"], list[str])
    assert_type(db.read(plan(a)), list[Item])
    assert_type(db.read(i.distinct()), list[Item])
    assert_type(db.read(select(i).sort(i.stock).offset(1).limit(3)), list[tuple[Item]])
    assert_type(db.read(plan(select(i), i)), list[Item])
    assert_type(db.read(plan(i, select(i)).distinct()), list[tuple[Item]])
    assert_type(db.read(select(i).one()), tuple[Item])
    assert_type(db.read(plan(p, select(i, p).distinct()).count()), int)
    assert_type(db.read(select(i, i.sku).exists()), bool)
    assert_type(db.write(plan(write, select(i)).count()), int)
    assert_type(db.read(plan(i, select(i, i.sku)).first()), tuple[Item, Sku] | None)
    assert_type(db.write(plan(write, select(i)).one()), tuple[Item])
    assert_type(db.write(plan(write, select(i)).first()), tuple[Item] | None)
    assert_type(db.write(plan(i, select(i).distinct(), literal)), list[Item])
    assert_type(db.write(plan(i, literal)), list[Item])
    with db.write() as tx:
        assert_type(tx.stage(literal), Staged[list[Item]])
        assert_type(tx.stage(literal.one()), Staged[Item])
        assert_type(tx.stage(Item.put(sku="Z", stock=0)), Staged[list[Item]])
    assert_type(db.read(i.sort(i.stock.desc())), list[Item])
    assert_type(db.read(p.sort(i.sku)), list[Purchase])
    # A Many can also denote a collection. The core checks field cardinality at build.
    i.sort(Item.tags, SortKey(a.tags), i.tags.desc())
    assert_type(db.read(i.sort(Item.sku.desc()).offset(1).limit(2)), list[Item])
    assert_type(db.read(i.one()), Item)
    assert_type(db.read(a.first()), Item | None)
    assert_type(db.write(p.delete().first()), Purchase | None)
    assert_type(db.write(write.count()), int)
    assert_type(db.read(cross(i, p)), list[tuple[Item, Purchase]])
    assert_type(db.read(plan(cross(i, p), select(i, p))), list[tuple[Item, Purchase]])
    assert_type(
        db.read(select(i, collect(p), optional(p))),
        list[tuple[Item, list[Purchase], Purchase | None]],
    )
    assert_type(db.read(select(a)), list[tuple[Item]])
    assert_type(db.read(select(a.where(Item.stock > 0))), list[tuple[Item]])
    assert_type(db.read(plan(i, select(a))), list[tuple[Item]])
    assert_type(db.write(plan(write, select(a))), list[tuple[Item]])
    assert_type(db.read(select(a.stock)), list[tuple[Stock]])
    assert_type(db.write(select(i, write)), list[tuple[Item, Item]])
    assert_type(db.read(select(i.sku, a.stock)), list[tuple[Sku, Stock]])
    assert_type(
        db.read(i.group_by(i.sku, a.stock).reduce(count())),
        list[tuple[tuple[Sku, Stock], tuple[int]]],
    )
    assert_type(
        db.read(i.group_by(Item.sku).reduce(mean(i.stock), max_(a.stock))),
        list[tuple[Sku, tuple[Double | None, Integer | None]]],
    )
    assert_type(db.read(i.reduce(count(), sum_(i.stock))), tuple[int, Integer])
    Sample.all().set(span=timedelta(hours=1))
    month = assert_type(TypeAdapter(Span).validate_python("P1M"), Span)
    Sample.where(Sample.span == month)
    decimal = Sample.all().amount
    assert_type(
        db.read(Sample.all().reduce(median(decimal), mean(decimal), std(decimal))),
        tuple[Decimal | None, Decimal | None, Double | None],
    )
    assert_type(db.read(select(i)), list[tuple[Item]])
    assert_type(db.read(select(i, p)), list[tuple[Item, Purchase]])
    assert_type(db.read(select(i, p, i.sku)), list[tuple[Item, Purchase, Sku]])
    assert_type(db.read(select(i, p, i.sku, i.stock)), list[tuple[Item, Purchase, Sku, Stock]])
    assert_type(db.read(select(i, p, i.sku, i.stock, optional(p))), list[_OptionalRow])
    assert_type(
        db.read(select(i, p, i.sku, i.stock, optional(p), collect(p))),
        list[tuple[*_OptionalRow, list[Purchase]]],
    )
    assert_type(
        db.read(select(i, p, i.sku, i.stock, optional(p), collect(p), a.stock - 1)),
        list[tuple[*_OptionalRow, list[Purchase], Integer | None]],
    )
    assert_type(
        db.read(select(i, p, i.sku, i.stock, optional(p), collect(p), a.stock - 1, a)),
        list[tuple[*_OptionalRow, list[Purchase], Integer | None, Item]],
    )
    assert_type(
        db.read(select(i, p, i.sku, i.stock, optional(p), collect(p), a.stock - 1, a, p)),
        list[tuple[object, ...]],
    )
    assert_type(db.write(select(i, i, i, i, i, i, i, i, write)), list[tuple[object, ...]])


def optional_owner(db: StepConnection) -> None:
    seller = Employee.all()
    sales = SpecialDeal.where(SpecialDeal.seller == seller)
    sale = optional(sales)
    assert_type(db.read(select(sale, sales.n)), list[tuple[SpecialDeal | None, N | None]])
    assert_type(
        db.read(select(seller, sale, sales.n)), list[tuple[Employee, SpecialDeal | None, N | None]]
    )
    assert_type(
        db.read(select(seller.iid, seller.code, sale)),
        list[tuple[Iid | None, Code | None, SpecialDeal | None]],
    )
    assert_type(
        db.read(select(sales.n, seller.code, seller)), list[tuple[N | None, Code, Employee]]
    )
    write = seller.set(n=1)
    assert_type(
        db.write(select(write, sale, sales.n)), list[tuple[Employee, SpecialDeal | None, N | None]]
    )
    assert_type(db.write(select(write, seller.code)), list[tuple[Employee, Code]])


def rejected(db: StepConnection) -> None:
    stamp = "2026-01-01T00:00:00Z"
    Meeting.get(stamp)  # E: zoned_key:reportAttributeAccessIssue,reportUnknownMemberType
    Webinar.get(stamp)  # E: inherited_zoned_key:reportAttributeAccessIssue,reportUnknownMemberType
    Meeting.get_exact(stamp)  # E: tz_exact:reportAttributeAccessIssue,reportUnknownMemberType
    Webinar.get_exact(stamp)  # E: sub_tz:reportAttributeAccessIssue,reportUnknownMemberType
    i = Item.all()
    opt = optional(i)
    opt.stock  # E: optional_column_field:reportAttributeAccessIssue,reportUnknownMemberType
    optional(i.stock)  # E: optional_scalar:reportArgumentType
    for _, stock in db.read(select(opt, i.stock)):
        stock.value  # E: nullable_scalar:reportOptionalMemberAccess
    w = i.set(stock=0)
    db.read(select(w, opt, i.stock))  # E: optional_write_column:reportArgumentType
    with db.read() as tx:
        tx.stage(w)  # E: read_block_write:reportArgumentType
    db.read(plan(w, i))  # E: write_prefix:reportArgumentType
    db.read(select(i, w))  # E: write_column:reportArgumentType
    db.read(select(i, i, i, i, i, i, i, i, w))  # E: wide_write_column:reportArgumentType
    plan(i, 3, w)  # E: non_stage:reportCallIssue,reportArgumentType
    plan(w, i.stock)  # E: rowless_tail:reportCallIssue,reportArgumentType
    plan(i.first(), i)  # E: terminal_prefix:reportCallIssue,reportArgumentType
    keyed = select(Item.get("A"))
    written = plan(w, select(i))
    keyed.reduce(count())  # E: keyed_reduce:reportAttributeAccessIssue,reportUnknownMemberType
    db.read(written.count())  # E: written_count:reportArgumentType
    written.exists()  # E: written_exists:reportAttributeAccessIssue,reportUnknownMemberType
    a = Item.get("A")
    a.set(get_=Item.tags)  # E: multi_class_set:reportArgumentType
    a.set(get_=a.tags)  # E: multi_keyed_set:reportArgumentType
    a.set(get_=i.tags)  # E: multi_scan_set:reportArgumentType
    Span("PT1H")  # E: duration_string:reportArgumentType
    Sample.all().set(span="PT1H")  # E: duration_set_string:reportArgumentType
    Sample.where(Sample.span == "PT1H")  # E: duration_eq_string:reportArgumentType
    Sample.where(Sample.all().span == "PT1H")  # E: many_duration_eq_string:reportArgumentType
    i.sort(Sample.span)  # E: duration_sort:reportArgumentType
    i.sort(Sample.all().span)  # E: many_duration_sort:reportArgumentType
    i.group_by(None)  # E: none_key:reportArgumentType
    i.group_by({"bad": 5})  # E: mapping_key:reportArgumentType
    count("sku")  # E: count_label:reportArgumentType
    sum_(i.sku)  # E: text_sum:reportCallIssue,reportArgumentType


async def asynchronous(policy: DirectConnectionPolicy) -> None:
    direct = assert_type(await connect_async(policy), AsyncStepConnection)
    db = assert_type(
        await connect_proxy_async("http://localhost", headers=[("X-Test", "1")]),
        AsyncStepConnection,
    )
    view = direct.with_limits(QueryExecutionResourceLimits(items=3)).with_cancellation(
        QueryCancellation()
    )
    assert_type(await asyncio.create_task(view.read(Item.get("a"))), list[Item])
    assert_type(await db.write(Item.insert(sku="b", stock=1)), list[Item])
    async with db.write() as tx:
        inserted = assert_type(tx.stage(Item.insert(sku="c", stock=1)), Staged[list[Item]])
    assert_type(inserted.result(), list[Item])
    async with view.read() as reader:
        counted = reader.stage(Item.all().count())
        reader.stage(Item.insert(sku="d", stock=1))  # E: async_read_stage_write:reportArgumentType
    assert_type(counted.result(), int)
    await db.read(Item.insert(sku="d", stock=1))  # E: async_read_write:reportArgumentType
    await direct.close()
    await db.close()
