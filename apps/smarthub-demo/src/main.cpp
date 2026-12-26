#include <cstdio>
#include <cstring>

int main(int argc, char* argv[]) {
    if (argc == 1 || (argc == 2 && std::strcmp(argv[1], "--help") == 0)) {
        std::puts("SmartHub demo module\n"
                  "Usage: smarthub-demo [--hello | --version | --help]");
        return 0;
    }
    if (argc == 2 && std::strcmp(argv[1], "--hello") == 0) {
        std::puts("Hello from SmartHub!");
        return 0;
    }
    if (argc == 2 && std::strcmp(argv[1], "--version") == 0) {
        std::puts("smarthub-demo 0.1.0");
        return 0;
    }
    std::fputs("Unknown arguments. Run smarthub-demo --help.\n", stderr);
    return 2;
}
