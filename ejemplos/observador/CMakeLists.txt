cmake_minimum_required(VERSION 3.16.0)
# En un proyecto tuyo puedes copiar la carpeta pinmon a <proyecto>/components
# y borrar esta linea.
list(APPEND EXTRA_COMPONENT_DIRS "${CMAKE_CURRENT_LIST_DIR}/../../firmware/components")
include($ENV{IDF_PATH}/tools/cmake/project.cmake)
project(pinmon_ejemplo)
