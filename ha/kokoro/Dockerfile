# Kokoro-82M (af_heart) Wyoming TTS server for Home Assistant, CPU / ONNX.
# Server: nordwestt/kokoro-wyoming src/main.py at 3fe86d9 (reviewed 2026-12-15: no network
# calls; models are mounted, not downloaded), plus mkpatch.py (thread count, sentence pause,
# early first clause, espeak leak fix). Build on the G9: docker build --network host -t local/kokoro-wyoming:3 .
FROM python:3.12-slim
ENV PYTHONDONTWRITEBYTECODE=1 PIP_NO_CACHE_DIR=1
RUN pip install kokoro-onnx==0.4.5 onnxruntime==1.23.2 wyoming==1.10.2 sentence-stream==1.3.0
WORKDIR /app
COPY mkpatch.py /app/mkpatch.py
RUN python3 -c "import hashlib, urllib.request; \
d = urllib.request.urlopen('https://raw.githubusercontent.com/nordwestt/kokoro-wyoming/3fe86d9/src/main.py').read(); \
assert hashlib.sha256(d).hexdigest() == '201138033b4e769f332cc4e7feec5d6456ee4061c20eaab3f58bdd21fb9b217d'; \
open('/app/main.py.orig', 'wb').write(d)" \
 && python3 /app/mkpatch.py /app/main.py.orig /app/main.py && python3 -m py_compile /app/main.py
USER 1000:1000
ENTRYPOINT ["python3", "/app/main.py"]
