import inspect
import json
import sys
from pathlib import Path

if __package__ in {None, ""}:
    project_root = Path(__file__).resolve().parent.parent
    if str(project_root) not in sys.path:
        sys.path.insert(0, str(project_root))
    from service import input_service, output_service
else:
    from . import input_service, output_service

from flask import Flask, request
from werkzeug.serving import make_server


app = Flask(__name__)

INPUT_EXCLUDED = {"get_cur"}
OUTPUT_EXCLUDED = set()

PARAM_CASTERS = {
    "account_id": int,
    "hero_id": int,
    "personname": str,
    "benchmark_key": str,
}


def _cast_rank(value):
    if value is None:
        return None

    rank_text = str(value).strip().lower()

    if rank_text in {"", "none", "null"}:
        return None

    return int(value)


PARAM_CASTERS["rank"] = _cast_rank


def _get_public_functions(module, excluded_names):
    functions = {}

    for name, func in inspect.getmembers(module, inspect.isfunction):
        if func.__module__ != module.__name__:
            continue
        if name.startswith("_") or name in excluded_names:
            continue
        functions[name] = func

    return functions


def _coerce_parameter(name, value):
    caster = PARAM_CASTERS.get(name, str)
    return caster(value)


def _get_request_params(method):
    if method == "GET":
        return request.args.to_dict()

    json_data = request.get_json(silent=True)

    if isinstance(json_data, dict):
        return json_data

    if request.form:
        return request.form.to_dict()

    return request.args.to_dict()


def _build_kwargs(func, raw_params):
    kwargs = {}
    missing = []
    invalid = []

    for name, parameter in inspect.signature(func).parameters.items():
        if name not in raw_params:
            if parameter.default is inspect.Signature.empty:
                missing.append(name)
            continue

        try:
            kwargs[name] = _coerce_parameter(name, raw_params[name])
        except (TypeError, ValueError):
            invalid.append(name)

    return kwargs, missing, invalid


def _make_route(func, method):
    def route():
        raw_params = _get_request_params(method)
        kwargs, missing, invalid = _build_kwargs(func, raw_params)

        if missing:
            return {
                "error": "missing required parameters",
                "function": func.__name__,
                "missing": missing,
            }, 400

        if invalid:
            return {
                "error": "invalid parameters",
                "function": func.__name__,
                "invalid": invalid,
            }, 400

        try:
            return func(**kwargs)
        except Exception as exc:
            return {
                "error": "internal server error",
                "function": func.__name__,
                "details": str(exc),
            }, 500

    route.__name__ = f"{method.lower()}_{func.__name__}"
    route.__doc__ = func.__doc__
    return route


def _route_meta(method, path, func):
    return {
        "method": method,
        "path": path,
        "params": list(inspect.signature(func).parameters.keys()),
    }


def _register_service_routes():
    routes = {"input": {}, "output": {}}

    for name, func in _get_public_functions(input_service, INPUT_EXCLUDED).items():
        path = f"/input/{name}"
        app.add_url_rule(
            path,
            endpoint=f"input_{name}",
            view_func=_make_route(func, "POST"),
            methods=["POST"],
        )
        routes["input"][name] = _route_meta("POST", path, func)

    for name, func in _get_public_functions(output_service, OUTPUT_EXCLUDED).items():
        path = f"/output/{name}"
        app.add_url_rule(
            path,
            endpoint=f"output_{name}",
            view_func=_make_route(func, "POST"),
            methods=["POST"],
        )
        routes["output"][name] = _route_meta("POST", path, func)

    return routes


ROUTES = _register_service_routes()


@app.get("/")
def index():
    return {
        "service": "vibe-dota-api",
        "routes": ROUTES,
    }


@app.get("/routes")
def routes():
    return ROUTES


def create_server(host="127.0.0.1", port=8010):
    server = make_server(host, port, app)
    actual_host, actual_port = server.socket.getsockname()[:2]
    return server, actual_host, actual_port


def run_server(host="127.0.0.1", port=8010):
    server, actual_host, actual_port = create_server(host, port)

    # Print the chosen host/port so the launcher or frontend can discover it.
    print(
        json.dumps(
            {
                "host": actual_host,
                "port": actual_port,
                "routes": {
                    "index": f"http://{actual_host}:{actual_port}/",
                    "routes": f"http://{actual_host}:{actual_port}/routes",
                },
            }
        ),
        flush=True,
    )

    server.serve_forever()


if __name__ == "__main__":
    run_server()
