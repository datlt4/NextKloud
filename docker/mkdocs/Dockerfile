# Build context: repository root.
FROM python:3.12-slim
RUN apt-get update && apt-get install -y --no-install-recommends curl ca-certificates && rm -rf /var/lib/apt/lists/*
RUN pip install --no-cache-dir mkdocs-material pymdown-extensions
# KaTeX chạy offline (CSP của site chỉ cho script 'self')
RUN curl -fsSL https://github.com/KaTeX/KaTeX/releases/download/v0.16.11/katex.tar.gz | tar xz -C /opt
WORKDIR /app
COPY docker/mkdocs/server.py docker/mkdocs/convert.py ./
COPY docker/mkdocs/assets ./assets
ENV KATEX_DIR=/opt/katex PORT=8017
EXPOSE 8017
CMD ["python", "server.py"]
