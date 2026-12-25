FROM python:3.12-slim
COPY requirements.txt /app/requirements.txt
RUN pip install --no-cache-dir -r /app/requirements.txt
COPY server.py heard_log.py correct.py common_words.txt food_words.txt corrections.txt /app/
ENV HF_HOME=/data PYTHONUNBUFFERED=1
USER 1000:1000
CMD ["python", "/app/server.py"]
