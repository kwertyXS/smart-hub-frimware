cmake_minimum_required(VERSION 3.18)
project(smarthub-demo VERSION 0.1.0 LANGUAGES CXX)

add_executable(smarthub-demo src/main.cpp)
target_compile_features(smarthub-demo PRIVATE cxx_std_17)
install(TARGETS smarthub-demo RUNTIME DESTINATION bin)
