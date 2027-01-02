"""Notice packaging must preserve reviewed text and stop on upstream changes."""

import hashlib
import json

import pytest

from scripts import proto_notices as notices


def test_notice_html_and_digest(tmp_path, monkeypatch):
    html = (b'<main>navigation<article><h2>Heading</h2><p>One &amp; two<br>'
            b'<a href="https://example.test/">More</a></p><style>css</style></article>footer</main>')
    content = b"Heading\n\nOne & two\nMore (https://example.test/)\n"
    digest = hashlib.sha256(content).hexdigest()
    monkeypatch.setattr(notices, "SOURCES", {"NOTICE.txt": ("fixture", digest)})
    dest = tmp_path / "out"
    with pytest.raises(ValueError, match="changed"):
        notices.collect(dest, lambda _: html.replace(b"One", b"Three"))
    assert not dest.exists()
    notices.collect(dest, lambda _: html)
    assert (dest / "NOTICE.txt").read_bytes() == content
    manifest = json.loads((dest / "manifest.json").read_text())
    assert manifest["files"]["NOTICE.txt"] == {"url": "fixture", "sha256": digest}
    with pytest.raises(FileExistsError):
        notices.collect(dest, lambda _: html)
