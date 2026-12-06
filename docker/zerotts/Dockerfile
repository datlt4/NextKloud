# ZeroTTS GPU (giọng Mai Chi) cho PC có card NVIDIA: onnxruntime-gpu trên CUDA 12 + cuDNN 9, model nạp sẵn trong image.
FROM nvidia/cuda:12.4.1-cudnn-runtime-ubuntu22.04
RUN apt-get update && apt-get install -y --no-install-recommends python3 python3-pip libsndfile1 libportaudio2 \
    && rm -rf /var/lib/apt/lists/*
RUN pip3 install --no-cache-dir zerotts==0.1.5 && pip3 uninstall -y onnxruntime \
    && pip3 install --no-cache-dir onnxruntime-gpu==1.20.2
ENV HF_HOME=/models
RUN python3 -c "from zerotts import resolve_model_dir; print(resolve_model_dir('zeroweight-ai/ZeroTTS'))"
COPY server.py /app/server.py
EXPOSE 7864
CMD ["python3", "/app/server.py"]
