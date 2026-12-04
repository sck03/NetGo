"""Bounded retry for explicitly transient Gradle download failures."""
from collections import deque
from pathlib import Path
import subprocess
import time

def gradle(args, *, cwd, env, log):
    log = Path(log)
    log.parent.mkdir(parents=True, exist_ok=True)
    for attempt in range(3):
        tail = deque(maxlen=200)
        with log.open('a', encoding='utf-8') as output:
            output.write('Attempt %d: %s\n' % (attempt + 1, ' '.join(map(str, args))))
            with subprocess.Popen(list(map(str, args)), cwd=cwd, env=env,
                                  stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                  text=True, encoding='utf-8', errors='replace') as process:
                for line in process.stdout:
                    print(line, end='', flush=True)
                    output.write(line)
                    tail.append(line)
                code = process.wait()
        if code == 0:
            return
        detail = ''.join(tail).lower()
        downloading = any(x in detail for x in ('could not get', 'could not head', 'could not resolve', 'could not download'))
        temporary = any(x in detail for x in ('read timed out', 'connect timed out', 'connection reset',
                                               'status code 429', 'status code 502', 'status code 503', 'status code 504'))
        if attempt == 2 or not (downloading and temporary):
            raise subprocess.CalledProcessError(code, args)
        print('Temporary dependency download failure; retrying once dependencies are reachable.', flush=True)
        time.sleep(2 ** attempt)
