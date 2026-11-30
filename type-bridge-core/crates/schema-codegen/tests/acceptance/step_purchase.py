"""An atomic purchase, shared by the strict consumer and the live provider tests."""

from shop.models import Account, Item, OrderLine, plan

from type_bridge.steps import AsyncStepConnection, StepConnection

item = Item.get("I1").where(Item.stock > 0)
buyer = Account.get("A1").where(Account.balance >= item.price)
purchase = plan(
    item.set(stock=item.stock - 1),
    buyer.set(balance=buyer.balance - item.price),
    OrderLine.insert(order_id="O1", quantity=1, buyer=buyer, item=item),
).first()


def buy(db: StepConnection) -> OrderLine | None:
    return db.write(purchase)


async def buy_async(db: AsyncStepConnection) -> OrderLine | None:
    return await db.write(purchase)
