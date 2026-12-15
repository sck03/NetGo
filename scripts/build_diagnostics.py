"""Bounded retry for explicitly transient Gradle download failures."""
from pathlib import Path
import re
import subprocess
import time

_HTTP_FAILURE = re.compile(r'failed to get resource: (?:get|head)\. \[http (?:429|502|503|504)\b', re.I)

def gradle(args, *, cwd, env, log):
    log = Path(log)
    log.parent.mkdir(parents=True, exist_ok=True)
    for attempt in range(3):
        # Gradle prints HTTP details before the failure and may append hundreds
        # of stack frames. Keep evidence for this attempt only, not a log tail.
        downloading = temporary = False
        with log.open('a', encoding='utf-8') as output:
            output.write('Attempt %d: %s\n' % (attempt + 1, ' '.join(map(str, args))))
            with subprocess.Popen(list(map(str, args)), cwd=cwd, env=env,
                                  stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                  text=True, encoding='utf-8', errors='replace') as process:
                for line in process.stdout:
                    print(line, end='', flush=True)
                    output.write(line)
                    detail = line.lower()
                    downloading |= any(x in detail for x in ('could not get', 'could not head',
                                                              'could not resolve', 'could not download'))
                    temporary |= bool(_HTTP_FAILURE.search(line)) or any(x in detail for x in (
                        'read timed out', 'connect timed out', 'connection reset',
                        'status code 429', 'status code 502', 'status code 503', 'status code 504'))
                code = process.wait()
        if code == 0:
            return
        if attempt == 2 or not (downloading and temporary):
            raise subprocess.CalledProcessError(code, args)
        delay = 15 * (2 ** attempt)
        print(f'Temporary dependency download failure; retrying in {delay}s.', flush=True)
        time.sleep(delay)
