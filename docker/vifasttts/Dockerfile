# ViFastTts CPU (ONNX) giọng Ngọc Huyền — build tại chỗ trên mini PC (amd64) và Jetson Nano (arm64).
# Model: HuggingFace dvchd/vifasttts-ngochuyen-small (bản research, phi thương mại).
FROM python:3.11-slim-bookworm
RUN apt-get update && apt-get install -y --no-install-recommends git curl ca-certificates libgomp1 \
    && rm -rf /var/lib/apt/lists/*
RUN pip install --no-cache-dir numpy pyyaml typer scipy onnxruntime==1.32.0
ARG VIFAST_REF=45d4b18
RUN git clone https://github.com/dvchd/ViFastTts /opt/vifasttts && cd /opt/vifasttts \
    && git checkout "$VIFAST_REF" && pip install --no-cache-dir --no-deps -e .
ARG HF=https://huggingface.co/dvchd/vifasttts-ngochuyen-small/resolve/main/onnx
RUN mkdir /models && curl -fsSL -o /models/acoustic.onnx $HF/acoustic.onnx && curl -fsSL -o /models/vocoder.onnx $HF/vocoder.onnx \
    && echo "df61599a15984dccbf61c37d616258d22fc1af79abc681926e74142de7a376a3  /models/acoustic.onnx" | sha256sum -c \
    && echo "b3eb09cf5c3baac334b1c0bbea070d02e33e55572e3755865b986cd05cf6b03f  /models/vocoder.onnx" | sha256sum -c
COPY server.py /app/server.py
# số luồng ONNX / số đoạn cùng lúc: đặt theo máy trong compose
ENV VIFASTT_INTRA_THREADS=4 WORKERS=1 PORT=7862 PYTHONUNBUFFERED=1
EXPOSE 7862
WORKDIR /opt/vifasttts
CMD ["python", "/app/server.py"]
