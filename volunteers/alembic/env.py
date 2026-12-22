import asyncio
import os

import alembic_postgresql_enum  # noqa: F401
from alembic import context
from dotenv import load_dotenv
from sqlalchemy import Connection
from sqlalchemy.ext.asyncio import create_async_engine

from volunteers.models.base import metadata


def do_run_migrations(connection: Connection) -> None:
    context.configure(connection=connection, target_metadata=metadata, include_schemas=False)
    with context.begin_transaction():
        context.run_migrations()


async def run_migrations() -> None:
    load_dotenv(".env")
    url = os.environ["VOLUNTEERS_DATABASE__URL"]
    engine = create_async_engine(url.replace("postgresql://", "postgresql+asyncpg://", 1))
    try:
        async with engine.connect() as connection:
            await connection.run_sync(do_run_migrations)
    finally:
        await engine.dispose()


asyncio.run(run_migrations())
