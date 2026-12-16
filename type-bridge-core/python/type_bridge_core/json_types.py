"""Recursive value types shared by the native JSON answer APIs."""

type JsonValue = None | bool | int | float | str | list[JsonValue] | dict[str, JsonValue]
