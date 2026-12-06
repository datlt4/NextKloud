# VieNeu-TTS v3 Turbo "lite" server (github.com/dotieuthien/vieneu-tts-lite, pinned): CUDA graph per 80 ms frame for
# every seat, POST /v1/audio/speech. Base = hienanh/vieneu (torch 2.8 cu128 + models already cached).
FROM hienanh/vieneu:latest
USER root
RUN uv pip install --python /opt/venv/bin/python "vieneu[cuda]==3.8.3" fastapi==0.120.2 uvicorn==0.38.0

ADD https://github.com/dotieuthien/vieneu-tts-lite/archive/959281f.tar.gz /tmp/vl.tgz
RUN mkdir -p /tmp/vl /app/results && tar -xzf /tmp/vl.tgz -C /tmp/vl --strip-components=1 \
 && cp -r /tmp/vl/lite/serve.py /tmp/vl/lite/bench_support.py /tmp/vl/lite/vieneu_lite /app/ \
 && rm -rf /tmp/vl /tmp/vl.tgz && chown -R app:app /app
USER app
WORKDIR /app
# PYTHONPATH: the base image puts vieneu 3.6.4 source first; the lite code needs the installed 3.8.3
ENV PYTHONPATH=/app MAX_STREAMS=16 WATERMARK=0 OMP_NUM_THREADS=4 PORT=7865
EXPOSE 7865
ENTRYPOINT []
CMD ["python", "-u", "serve.py"]
