# Prefect

Because [Prefect](https://www.prefect.io/) is in native Python, it's extremely
easy to integrate with PRQL.

Compile the PRQL query with `prqlc.compile`, then pass the SQL to any Prefect
database block. For example, with
[`prefect-sqlalchemy`](https://www.prefect.io/docs/integrations/prefect-sqlalchemy):

```python
import prqlc
from prefect import flow
from prefect_sqlalchemy import SqlAlchemyConnector


@flow
def run_prql(prql: str):
    sql = prqlc.compile(prql, prqlc.CompileOptions(target="sql.postgres"))
    with SqlAlchemyConnector.load("my-database") as connector:
        return connector.fetch_all(sql)
```

We're big fans of Prefect, and if there is anything that would make the
integration easier, please open an issue.
