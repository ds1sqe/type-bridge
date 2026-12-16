"""Recover from typed commit failures in the conformance purchase.

Pass program.purchase() as the statement and program.removed() as the
existence check for the same order, O1.
"""

from __future__ import annotations

import random
import time

from type_bridge import CommitConflict, CommitOutcomeUnknown
from type_bridge.steps import Plan, ReadPlan, StepConnection


# --8<-- [start:direct]
def buy(db: StepConnection, statement: Plan[int], *, attempts: int = 5) -> bool:
    """Return whether the purchase succeeded, retrying only commit conflicts."""
    for attempt in range(attempts):
        try:
            with db.write() as tx:
                bought = tx.stage(statement)
            # A zero count means stock or funds were insufficient.
            return bought.result() == 1
        except CommitConflict:
            # Nothing was stored. Retry the whole statement on a fresh snapshot.
            if attempt + 1 == attempts:
                raise
            time.sleep(random.uniform(0, 0.01 * 2**attempt))
    raise ValueError("attempts must be at least 1")


# --8<-- [end:direct]


# --8<-- [start:proxy]
def buy_over_proxy(proxy: StepConnection, statement: Plan[int], placed: ReadPlan[bool]) -> bool:
    """Commit once over the proxy. After a lost reply, check whether the order exists."""
    try:
        with proxy.write() as tx:
            bought = tx.stage(statement)
    except CommitOutcomeUnknown:
        # Replaying the write could charge the buyer twice.
        with proxy.read() as check:
            found = check.stage(placed)
        return found.result()
    return bought.result() == 1


# --8<-- [end:proxy]
