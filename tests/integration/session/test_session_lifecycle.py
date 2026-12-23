"""Integration tests for session and transaction lifecycle."""

import warnings

import pytest

from tests.utils.typeql import define_schema
from type_bridge import Database, TypeBridgeError
from type_bridge.session import TransactionContext
from type_bridge.typedb_driver import TransactionType


def _install_session_schema(database: Database) -> None:
    define_schema(
        database,
        """
        attribute SessionName, value string;
        attribute SessionAge, value integer;
        entity session_test_person,
            owns SessionName @key,
            owns SessionAge;
        """,
    )


@pytest.mark.integration
@pytest.mark.order(400)
class TestDatabaseLifecycle:
    """Tests for Database connection lifecycle."""

    def test_live_embedded_and_installed_connections_emit_no_deprecation_warning(
        self,
        test_database,
    ):
        """Retained live connections do not emit a deprecation warning."""
        from tests.integration.conftest import TEST_DB_ADDRESS, TEST_DB_HTTP_PORT

        database = Database(
            address=TEST_DB_ADDRESS,
            database=test_database,
            http_port=TEST_DB_HTTP_PORT,
        )
        try:
            with warnings.catch_warnings():
                warnings.simplefilter("error", DeprecationWarning)
                database.connect()
                from type_bridge import typedb_driver, version

                server = database.detected_server_version()
                assert server is not None
                try:
                    version.ensure_supported(typedb_driver.driver_version(), server)
                except version.UnsupportedVersionError as error:
                    pytest.skip(f"installed typedb-driver cannot serve this lane: {error}")
                _ = database.driver
            assert database.detected_server_version() is not None
        finally:
            database.close()

    def test_connect_creates_rust_handle(self, clean_db):
        """connect() should create a Rust database handle."""
        # clean_db is already connected
        assert getattr(clean_db, "_native_database", None) is not None

    def test_close_destroys_rust_handle(self, test_database):
        """close() should terminate and clear the Rust database handle."""
        from tests.integration.conftest import TEST_DB_ADDRESS, TEST_DB_HTTP_PORT

        db = Database(address=TEST_DB_ADDRESS, database=test_database, http_port=TEST_DB_HTTP_PORT)
        db.connect()
        rust_database = getattr(db, "_native_database", None)
        assert rust_database is not None
        assert rust_database.is_connected() is True
        db.close()
        db.close()
        assert getattr(db, "_native_database", None) is None
        assert rust_database.is_connected() is False
        # A closed handle refuses before reaching the server; Python sees the
        # provider failure every connection error lowers to.
        with pytest.raises(TypeBridgeError) as caught:
            rust_database.database_exists()
        assert caught.value.code == "provider_operation_failed"

    def test_context_manager_connect_close(self, test_database):
        """Database as context manager should connect and close."""
        from tests.integration.conftest import TEST_DB_ADDRESS, TEST_DB_HTTP_PORT

        with Database(
            address=TEST_DB_ADDRESS, database=test_database, http_port=TEST_DB_HTTP_PORT
        ) as db:
            assert getattr(db, "_native_database", None) is not None
        assert getattr(db, "_native_database", None) is None

    def test_database_exists_true(self, clean_db, test_database):
        """database_exists() should return True for existing database."""
        assert clean_db.database_exists() is True

    def test_database_exists_false(self):
        """database_exists() should return False for non-existing database."""
        from tests.integration.conftest import TEST_DB_ADDRESS, TEST_DB_HTTP_PORT

        db = Database(
            address=TEST_DB_ADDRESS, database="nonexistent_db_xyz", http_port=TEST_DB_HTTP_PORT
        )
        db.connect()
        try:
            assert db.database_exists() is False
        finally:
            db.close()


@pytest.mark.integration
@pytest.mark.order(401)
class TestDatabaseOperations:
    """Tests for database creation and deletion."""

    def test_create_database_when_not_exists(self):
        """create_database() should create a new database."""
        from tests.integration.conftest import TEST_DB_ADDRESS, TEST_DB_HTTP_PORT

        db_name = "test_create_new_db"

        db = Database(address=TEST_DB_ADDRESS, database=db_name, http_port=TEST_DB_HTTP_PORT)
        db.connect()
        try:
            if db.database_exists():
                db.delete_database()
            db.create_database()
            assert db.database_exists() is True
        finally:
            if db.database_exists():
                db.delete_database()
            db.close()

    def test_create_database_idempotent(self, clean_db, test_database):
        """create_database() should be idempotent (not error on existing)."""
        # Database already exists from clean_db fixture
        assert clean_db.database_exists() is True
        # Should not raise
        clean_db.create_database()
        assert clean_db.database_exists() is True

    def test_delete_database_when_exists(self):
        """delete_database() should delete an existing database."""
        from tests.integration.conftest import TEST_DB_ADDRESS, TEST_DB_HTTP_PORT

        db_name = "test_delete_db"

        db = Database(address=TEST_DB_ADDRESS, database=db_name, http_port=TEST_DB_HTTP_PORT)
        db.connect()
        try:
            db.create_database()
            assert db.database_exists() is True
            db.delete_database()
            assert db.database_exists() is False
        finally:
            db.close()

    def test_delete_database_idempotent(self):
        """delete_database() should be idempotent (not error on non-existing)."""
        from tests.integration.conftest import TEST_DB_ADDRESS, TEST_DB_HTTP_PORT

        db_name = "test_delete_nonexistent"

        db = Database(address=TEST_DB_ADDRESS, database=db_name, http_port=TEST_DB_HTTP_PORT)
        db.connect()
        try:
            if db.database_exists():
                db.delete_database()
            # Should not raise
            db.delete_database()
            assert db.database_exists() is False
        finally:
            db.close()

    def test_delete_refused_while_a_transaction_holds_the_database(self):
        """A delete TypeDB refuses as in use keeps its code (DBD2) and no text."""
        from tests.integration.conftest import TEST_DB_ADDRESS, TEST_DB_HTTP_PORT, TEST_DB_NAME

        db_name = f"{TEST_DB_NAME}_in_use"
        holder = Database(address=TEST_DB_ADDRESS, database=db_name, http_port=TEST_DB_HTTP_PORT)
        other = Database(address=TEST_DB_ADDRESS, database=db_name, http_port=TEST_DB_HTTP_PORT)
        holder.connect()
        other.connect()
        try:
            holder.create_database()
            with holder.raw_transaction("read"):
                with pytest.raises(TypeBridgeError) as caught:
                    other.delete_database()
                error = caught.value
                assert error.code == "provider_operation_failed"
                assert error.details["provider_code"] == {"kind": "text", "value": "DBD2"}
                assert error.failure is None
                assert db_name not in str(error) and "in use" not in str(error)
            other.delete_database()
            assert other.database_exists() is False
        finally:
            if other.database_exists():
                other.delete_database()
            holder.close()
            other.close()


@pytest.mark.integration
@pytest.mark.order(402)
class TestTransactionTypes:
    """Tests for different transaction types."""

    def test_read_transaction(self, clean_db):
        """Read transaction should allow queries."""
        _install_session_schema(clean_db)

        with clean_db.raw_transaction("read") as tx:
            # Should be able to read (even if empty)
            results = tx.execute_query("match $p isa session_test_person; fetch { $p.* };")
            assert results["answers"] == []

    def test_write_transaction(self, clean_db):
        """Write transaction should allow inserts."""
        _install_session_schema(clean_db)

        with clean_db.raw_transaction("write") as tx:
            tx.execute_query('insert $p isa session_test_person, has SessionName "Alice";')
            # Commit happens automatically on exit

        # Verify insert persisted
        with clean_db.raw_transaction("read") as tx:
            results = tx.execute_query("match $p isa session_test_person; fetch { $p.* };")
            assert len(results["answers"]) == 1

    def test_schema_transaction(self, clean_db):
        """Schema transaction should allow schema changes."""
        with clean_db.raw_transaction("schema") as tx:
            tx.execute_query("define attribute lifecycle_test_attr, value string;")
            # Commit happens automatically on exit

        # Verify schema change persisted
        schema = clean_db.get_schema()
        assert "lifecycle_test_attr" in schema


@pytest.mark.integration
@pytest.mark.order(403)
class TestTransactionOperations:
    """Tests for transaction operations."""

    def test_execute_returns_results(self, clean_db):
        """execute_query() should return the provider answer."""
        _install_session_schema(clean_db)

        # Insert test data
        with clean_db.raw_transaction("write") as tx:
            tx.execute_query('insert $p isa session_test_person, has SessionName "Bob";')

        # Execute read query
        with clean_db.raw_transaction("read") as tx:
            results = tx.execute_query("match $p isa session_test_person; fetch { $p.* };")
            assert len(results["answers"]) == 1
            # Result should contain the person data
            assert any("Bob" in str(r) for r in results["answers"])

    def test_is_open_property(self, clean_db):
        """is_open should reflect transaction state."""
        _install_session_schema(clean_db)

        with TransactionContext(clean_db, TransactionType.READ) as tx:
            assert tx.transaction.is_open is True

    def test_explicit_commit(self, clean_db):
        """Explicit commit should persist changes."""
        _install_session_schema(clean_db)

        with clean_db.raw_transaction("write") as tx:
            tx.execute_query('insert $p isa session_test_person, has SessionName "Charlie";')
            tx.commit()

        # Verify persisted
        with clean_db.raw_transaction("read") as tx:
            results = tx.execute_query("match $p isa session_test_person; fetch { $p.* };")
            assert len(results["answers"]) == 1


@pytest.mark.integration
@pytest.mark.order(404)
class TestExecuteQuery:
    """Tests for Database.execute_query() convenience method."""

    def test_execute_query_read(self, clean_db):
        """execute_query with read type should return results."""
        _install_session_schema(clean_db)

        results = clean_db.execute_query(
            "match $p isa session_test_person; fetch { $p.* };", transaction_type="read"
        )
        assert results["answers"] == []

    def test_execute_query_write_commits(self, clean_db):
        """execute_query with write type should commit changes."""
        _install_session_schema(clean_db)

        clean_db.execute_query(
            'insert $p isa session_test_person, has SessionName "Dave";', transaction_type="write"
        )

        # Verify committed
        results = clean_db.execute_query(
            "match $p isa session_test_person; fetch { $p.* };", transaction_type="read"
        )
        assert len(results["answers"]) == 1

    def test_execute_query_schema_commits(self, clean_db):
        """execute_query with schema type should commit changes."""
        clean_db.execute_query(
            "define attribute execute_query_test_attr, value string;", transaction_type="schema"
        )

        # Verify committed
        schema = clean_db.get_schema()
        assert "execute_query_test_attr" in schema


@pytest.mark.integration
@pytest.mark.order(405)
class TestGetSchema:
    """Tests for Database.get_schema() method."""

    def test_get_schema_returns_string(self, clean_db):
        """get_schema() should return schema as string."""
        schema = clean_db.get_schema()
        assert isinstance(schema, str)

    def test_get_schema_includes_defined_types(self, clean_db):
        """get_schema() should include defined types."""
        _install_session_schema(clean_db)

        schema = clean_db.get_schema()
        assert "session_test_person" in schema
        assert "SessionName" in schema


@pytest.mark.integration
@pytest.mark.parametrize("path", ["native", "driver"])
@pytest.mark.parametrize(("username", "password"), [("alice", ""), ("", ""), ("alice", None)])
def test_partial_credentials_never_substitute_admin_live(
    clean_db: Database,
    path: str,
    username: str,
    password: str | None,
) -> None:
    assert clean_db.database_exists()
    database = Database(
        address=clean_db.address,
        database=clean_db.database_name,
        http_port=clean_db.http_port,
        username=username,
        password=password,
    )
    try:
        with pytest.raises(ValueError, match="username and password"):
            if path == "native":
                database.connect()
            else:
                _ = database.driver
        assert getattr(database, "_native_database", None) is None
        assert database._driver is None
    finally:
        database.close()
