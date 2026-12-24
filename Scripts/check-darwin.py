#!/usr/bin/env python3
"""Check the native products after Scripts/build-apple.sh --bindings-only."""

from collections import deque
from graphlib import TopologicalSorter
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import unittest


PACKAGE = Path(__file__).resolve().parents[1] / "platforms" / "darwin"
HOST = "YondaHostKit"
HOST_UI = "YondaHostUI"
VIEWER = "YondaViewerKit"
KITS = {HOST, VIEWER}
CODECS = {"YondaVideo", "YondaAudio"}
SHARED = {"YondaCore", "YondaSupport"} | CODECS
ROLES = KITS | {HOST_UI}
PRODUCTS = {"Yonda": ROLES, "YondaHost": {HOST}, "YondaViewer": {VIEWER}}


def paths_from(root, graph):
    """Return one shortest dependency path to each reachable local target."""
    paths = {root: root}
    queue = deque([root])
    while queue:
        source = queue.popleft()
        for target in sorted(graph[source]):
            if target not in paths:
                paths[target] = f"{paths[source]} -> {target}"
                queue.append(target)
    return paths


def shared_violations(graph, sources):
    """A Swift source target reachable from Shared must itself be shared."""
    shared = {name for name, path in sources.items() if path.parts[:2] == ("Sources", "Shared")}
    for name in sorted(SHARED - shared):
        yield f"{name} belongs in Sources/Shared. Keep platform-specific code in its caller."
    for name in sorted(shared):
        paths = paths_from(name, graph)
        for other in sorted((sources.keys() - shared) & paths.keys()):
            yield f"{paths[other]}: shared code cannot use the platform implementation in {sources[other]}."


def swift_files(target):
    return [PACKAGE / target["path"] / f for f in target["sources"] if f.endswith(".swift")]


def violations(graph, kinds, products):
    """Check the roles a product includes, even through new intermediate targets."""
    for name in sorted(ROLES | SHARED):
        if kinds.get(name) != "library":
            yield f"{name} must be a library so the products can reuse it."

    for product, expected in PRODUCTS.items():
        roots = products.get(product, [])
        if len(roots) != 1 or kinds.get(roots[0]) != "executable":
            yield f"{product} needs one executable target in Package.swift."
            continue
        paths = paths_from(roots[0], graph)
        for module in sorted(expected - paths.keys()):
            yield f"{product} is missing {module}. Compose its roles in the executable."
        for module in sorted((ROLES - expected) & paths.keys()):
            yield f"{paths[module]}: keep {module} out of {product}."

    for name in sorted(graph):
        if kinds[name] == "test":
            continue
        for dependency in sorted(graph[name]):
            if kinds[dependency] in {"executable", "test"}:
                yield f"{name} -> {dependency}: production code cannot depend on an entry point or test."
        if name in ROLES | SHARED:
            paths = paths_from(name, graph)
            allowed = {HOST, HOST_UI} if name == HOST_UI else {name}
            for other in sorted((ROLES - allowed) & paths.keys()):
                yield f"{paths[other]}: compose roles in the app. Keep the kits and shared code independent."
            if name in CODECS:
                for dependency in sorted({"YondaCore", "YondaSupport", "yonda_coreFFI"} & paths.keys()):
                    yield f"{paths[dependency]}: keep codecs independent of bindings and app utilities."


def swift_imports(module, files):
    """Ask Swift about imports in both configurations of the selected sources."""
    imports = set()
    command = ["swiftc", "-emit-imported-modules", "-module-name", module, "-D", "SWIFT_PACKAGE"]
    for flags in ([], ["-D", "DEBUG"]):
        output = subprocess.check_output([*command, *flags, *files], text=True)
        imports.update(output.splitlines())
    return imports


class DarwinBoundaries(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        # SwiftPM resolves target paths, source exclusions and product membership.
        # The generated binary target must exist before it can describe the package.
        command = ["swift", "package", "--package-path", PACKAGE, "describe", "--type", "json"]
        try:
            package = json.loads(subprocess.check_output(command, text=True))
        except subprocess.CalledProcessError as error:
            raise RuntimeError("Check Package.swift and run Scripts/build-apple.sh --bindings-only first.") from error
        cls.targets = package["targets"]
        cls.kinds = {t["name"]: t["type"] for t in cls.targets}
        cls.graph = {t["name"]: set(t.get("target_dependencies", [])) for t in cls.targets}
        cls.products = {p["name"]: p["targets"] for p in package["products"] if "executable" in p["type"]}
        cls.swift = {t["name"]: t for t in cls.targets if t["module_type"] == "SwiftTarget" and t["type"] != "test"}

    def test_package_boundaries(self):
        errors = list(violations(self.graph, self.kinds, self.products))
        if errors:
            self.fail("\n" + "\n".join(errors))

    def test_shared_dependencies(self):
        sources = {name: Path(target["path"]) for name, target in self.swift.items()}
        errors = list(shared_violations(self.graph, sources))
        if errors:
            self.fail("\n" + "\n".join(errors))

    def test_shared_modules_compile_for_ios(self):
        # The macOS XCFramework cannot link on iOS. Only use the generated C
        # declarations to compile the Swift sources against each installed SDK.
        for sdk, suffix in [("iphoneos", ""), ("iphonesimulator", "-simulator")]:
            with self.subTest(sdk=sdk), TemporaryDirectory() as output:
                result = subprocess.run(["xcrun", "--sdk", sdk, "--show-sdk-path"], capture_output=True, text=True)
                if result.returncode:
                    self.skipTest(f"{sdk} SDK unavailable")
                for name in TopologicalSorter(self.graph).static_order():
                    target = self.swift.get(name)
                    if not target or Path(target["path"]).parts[:2] != ("Sources", "Shared"):
                        continue
                    module = target["c99name"]
                    subprocess.run([
                        "swiftc", "-sdk", result.stdout.strip(), "-target", "arm64-apple-ios26.0" + suffix,
                        "-swift-version", "5", "-parse-as-library", "-D", "SWIFT_PACKAGE",
                        "-I", PACKAGE / "Generated/Headers", "-I", output, "-module-name", module,
                        "-emit-module", "-emit-module-path", Path(output) / f"{module}.swiftmodule",
                        *swift_files(target),
                    ], check=True)

    def test_local_imports_are_reachable(self):
        # A combined build may leave an unrelated module on the search path.
        # A local import may come from a transitive dependency.
        modules = {t["c99name"]: t["name"] for t in self.targets}
        for name, target in self.swift.items():
            with self.subTest(target=name):
                files = swift_files(target)
                self.assertTrue(files, f"SwiftPM found no Swift sources for {name}.")
                imported = swift_imports(target["c99name"], files)
                local = {modules[m] for m in imported if m in modules}
                unexpected = sorted(local - paths_from(name, self.graph).keys())
                if unexpected:
                    self.fail(f"{name} imports {', '.join(unexpected)} outside its dependency graph. "
                              "Check the role boundary.")

    def test_import_scan_checks_both_conditions_and_ignores_comments(self):
        with TemporaryDirectory() as directory:
            source = Path(directory) / "Example.swift"
            source.write_text(
                "// import YondaSupport\n"
                "#if SWIFT_PACKAGE && DEBUG\nimport YondaHostKit\n"
                "#else\nimport YondaViewerKit\n#endif\n"
            )
            imported = swift_imports("Example", [source])
            self.assertEqual(KITS, imported & (KITS | SHARED))


class BoundaryExamples(unittest.TestCase):
    """These counterexamples stay independent of changes to the real manifest."""

    def setUp(self):
        self.products = {"Yonda": ["Full"], "YondaHost": ["Share"], "YondaViewer": ["Watch"]}
        self.graph = {name: set() for name in ROLES | SHARED | {"Helper"}}
        self.graph.update(Full={HOST, HOST_UI, VIEWER}, Share={HOST}, Watch={VIEWER}, Tests={HOST, VIEWER})
        self.kinds = {name: "library" for name in self.graph}
        self.kinds.update(Full="executable", Share="executable", Watch="executable", Tests="test")

    def errors(self):
        return "\n".join(violations(self.graph, self.kinds, self.products))

    def test_rejects_cross_role_and_reverse_dependencies(self):
        for source, forbidden in [
            (HOST, VIEWER), (VIEWER, HOST), ("YondaSupport", HOST), ("YondaCore", VIEWER),
            ("YondaVideo", "YondaCore"), ("YondaVideo", VIEWER),
            ("YondaAudio", "YondaSupport"), ("YondaAudio", HOST), (HOST, "Full"), (VIEWER, "Tests"),
        ]:
            with self.subTest(source=source, forbidden=forbidden):
                self.graph[source].add(forbidden)
                self.assertIn(f"{source} -> {forbidden}:", self.errors())
                self.graph[source].remove(forbidden)

    def test_intermediate_target_cannot_hide_a_role(self):
        self.graph[VIEWER].add("Helper")
        self.assertEqual("", self.errors())
        self.graph["Helper"].add(HOST)
        self.assertIn(f"{VIEWER} -> Helper -> {HOST}:", self.errors())

    def test_shared_code_cannot_reach_a_platform_utility_through_a_helper(self):
        sources = {name: Path("Sources/Shared") / name for name in SHARED | {"Helper"}}
        sources["Desktop"] = Path("Sources/macOS/Desktop")
        self.graph["Desktop"] = set()
        self.graph["YondaSupport"].add("Helper")
        self.assertEqual([], list(shared_violations(self.graph, sources)))
        self.graph["Helper"].add("Desktop")
        errors = "\n".join(shared_violations(self.graph, sources))
        self.assertIn("YondaSupport -> Helper -> Desktop:", errors)
        self.assertIn("Helper -> Desktop:", errors)

    def test_moving_a_shared_target_cannot_bypass_the_check(self):
        sources = {name: Path("Sources/Shared") / name for name in SHARED}
        sources["YondaVideo"] = Path("Sources/macOS/YondaVideo")
        self.assertIn("YondaVideo belongs in Sources/Shared", "\n".join(shared_violations(self.graph, sources)))

    def test_standalone_products_cannot_add_the_other_role(self):
        self.graph["Share"].add(VIEWER)
        self.graph["Watch"].add(HOST)
        self.assertIn(f"Share -> {VIEWER}:", self.errors())
        self.assertIn(f"Watch -> {HOST}:", self.errors())

    def test_terminal_host_cannot_pull_in_sharing_controls(self):
        self.graph["Share"].add("Helper")
        self.assertEqual("", self.errors())
        self.graph["Helper"].add(HOST_UI)
        self.assertIn(f"Share -> Helper -> {HOST_UI}:", self.errors())

    def test_sharing_controls_can_use_the_host_but_cannot_require_a_viewer(self):
        self.graph[HOST_UI].update({HOST, "Helper"})
        self.assertEqual("", self.errors())
        self.graph["Helper"].add(VIEWER)
        self.assertIn(f"{HOST_UI} -> Helper -> {VIEWER}:", self.errors())

    def test_products_must_keep_their_roles(self):
        self.graph["Full"].remove(HOST)
        self.graph["Watch"].clear()
        self.assertIn(f"Yonda is missing {HOST}", self.errors())
        self.assertIn(f"YondaViewer is missing {VIEWER}", self.errors())

    def test_a_target_alone_is_not_a_build_product(self):
        del self.products["YondaHost"]
        self.assertIn("YondaHost needs one executable", self.errors())


if __name__ == "__main__":
    unittest.main()
