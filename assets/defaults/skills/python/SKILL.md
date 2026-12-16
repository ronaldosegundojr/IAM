---
name: python
description: Criar, organizar, testar e depurar código Python (scripts, APIs FastAPI/Flask, automação, dados com pandas, ML). Use em qualquer tarefa com arquivos .py, requirements, pyproject ou ambientes virtuais.
---

# Python

Ambiente
- Prefira `uv` se existir (`uv init`, `uv add pacote`, `uv run arquivo.py`). Senão: `python -m venv .venv` e ative (Windows: `.venv\Scripts\Activate.ps1`; Linux: `source .venv/bin/activate`), depois `pip install -r requirements.txt`.
- Nunca instale pacotes no Python global do sistema sem o usuário pedir.

Estrutura de projeto
```
projeto/
  pyproject.toml        # dependências e ferramentas
  src/projeto/__init__.py
  src/projeto/main.py
  tests/test_main.py
  .gitignore            # .venv/ __pycache__/ .env
```

Padrões
- Tipagem com type hints; `dataclasses` ou `pydantic` para dados estruturados.
- `pathlib.Path` para caminhos (funciona igual em Windows e Linux); `encoding="utf-8"` ao abrir arquivos.
- Configuração por variáveis de ambiente (`os.environ` / `python-dotenv`), nunca segredos no código.
- Logs com `logging`, não `print`, em código de produção.
- APIs: FastAPI + uvicorn (`uvicorn app:app --reload`). Dados: pandas/polars. Gráficos: matplotlib/plotly.

Verificação
- Rode o script/testes depois de mudar: `pytest -q`, `python -m projeto`.
- Lint/format se configurados: `ruff check .`, `ruff format .`, `mypy src`.
